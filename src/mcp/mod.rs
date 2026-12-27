//! The MCP server: the same management operations as the console, offered to AI clients as tools,
//! plus record tools that read and write resource data under the caller's permissions.
//!
//! Tools only translate between MCP arguments and [`crate::actions`] or the REST API's
//! authorization, so they obey the same rules as the console and `/v1`. The server holds no
//! transport: the `mcp:stdio` command serves the registry tools to a trusted local client, and
//! `/mcp` serves a [`Charter::session`] for each request authenticated by an access token.

use std::future::Future;

use laravel::context::Context;
use rmcp::handler::server::common::reject_cursor;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult,
    PaginatedRequestParams, ProtocolVersion, ResultType, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::Instrument;

use crate::config::charter::Charter as CharterConfig;
use crate::models::User;
use crate::support::ledger::{self, Source};
use crate::support::registry::Registry;
use crate::support::tokens::Principal;

mod config;
mod fields;
mod ledger_tools;
mod lookup;
mod permissions;
mod records;
mod resources;
mod roles;
mod users;
mod webhooks;

const REGISTRY_INSTRUCTIONS: &str = "\
Manage a Charter registry. A resource is a data collection exposed by the API, a field is a typed \
attribute, and a field is attached to a resource through a binding that holds its per-resource rules \
(required, validations, default, and optional editor layout via section and position). A field marked \
sensitive stores encrypted values; unique, searchable and sortable are refused on sensitive fields, \
and relation fields cannot be sensitive. A role is granted permissions: one action (create, read, update, \
delete) on one resource, limited to named fields and optionally to rows that match filters. Users hold \
roles. Records can be addressed by id or by name (users by email). Every write is recorded in the \
ledger. Deleting a resource drops its data table, so confirm with the person you are helping first. \
When you already know the rest, pass fields to resources_create, a resource to fields_create, several \
actions to permissions_grant, and permissions and users to roles_create.";

const RECORD_INSTRUCTIONS: &str = "\
Read and write the records of Charter resources with list_records, get_record, create_record, \
update_record and delete_record. Each tool only offers the resources your role may use it on, and \
your role may further limit which fields you see or write and which records you can reach. Charter \
masks sensitive fields unless you pass reveal: true on list_records or get_record. Reveal returns \
plaintext only when CHARTER_REVEAL_SECRETS=true and your role may read the field.";

const SERVER_ERROR: &str = "the tool failed because of a server error, which has been logged for the administrators";

/// One value, or a list of them. Existing callers send the single form.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub(super) enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    fn into_list(self) -> (bool, Vec<T>) {
        match self {
            Self::One(item) => (false, vec![item]),
            Self::Many(items) => (true, items),
        }
    }
}

/// The Charter MCP server.
#[derive(Clone)]
pub struct Charter {
    context: Context,
    /// The authenticated caller over HTTP; `None` for the trusted local stdio client.
    session: Option<Session>,
    tool_router: ToolRouter<Self>,
}

#[derive(Clone)]
struct Session {
    principal: Principal,
    admin: bool,
}

impl Charter {
    /// Build the registry server for a trusted local client, inside the running application so
    /// tools can use the database.
    ///
    /// # Panics
    ///
    /// Panics outside the application.
    pub fn new() -> Self {
        ledger::source(Source::Mcp);

        Self {
            context: current_context(),
            session: None,
            tool_router: Self::registry_router(),
        }
    }

    /// Build the server for one authenticated caller: record tools for the resources their roles
    /// reach and, when they hold the configured admin role, the registry tools too.
    ///
    /// The admin role is checked against the database rather than the principal, whose roles may
    /// be cached for up to `CHARTER_TOKEN_CACHE_TTL`.
    ///
    /// # Errors
    ///
    /// Fails with [`ModelNotFound`](laravel::model::ModelNotFound) when the caller's user no
    /// longer exists, so no tool ever runs without a user to attribute it to.
    ///
    /// # Panics
    ///
    /// Panics outside the application.
    pub async fn session(principal: Principal) -> laravel::Result<Self> {
        let user = User::query()
            .filter(User::id.eq(principal.user_id))
            .first_or_fail()
            .await?;
        let admin = user.has_role(&admin_role()).await?;

        ledger::source(Source::Mcp);

        if admin {
            ledger::acting_as(&user).await?;
        }

        let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
        let mut tool_router = Self::records_router(&snapshot, &principal.role_ids());

        if admin {
            tool_router += Self::registry_router();
        }

        Ok(Self {
            context: current_context(),
            session: Some(Session { principal, admin }),
            tool_router,
        })
    }

    fn registry_router() -> ToolRouter<Self> {
        Self::resources_router()
            + Self::fields_router()
            + Self::roles_router()
            + Self::permissions_router()
            + Self::users_router()
            + Self::ledger_router()
            + Self::config_router()
            + Self::webhooks_router()
    }

    /// Run a tool in the application's context, turning errors into tool errors the model can read and act on.
    async fn run(&self, work: impl Future<Output = laravel::Result<Value>>) -> CallToolResult {
        self.context
            .clone()
            .scope(async {
                match work.await {
                    Ok(value) => CallToolResult::structured(value),
                    Err(error) => CallToolResult::error(vec![ContentBlock::text(self.failure(error))]),
                }
            })
            .await
    }

    /// What the caller is told about a failed tool. The trusted local client sees every error; a
    /// remote caller sees refusals and the application's own messages, while anything else is
    /// reported with its causes and kept from them.
    fn failure(&self, error: laravel::Error) -> String {
        if self.session.is_none() || is_for_caller(&error) {
            return error.to_string();
        }

        laravel::report(error);

        String::from(SERVER_ERROR)
    }

    fn instructions(&self) -> String {
        match &self.session {
            None => REGISTRY_INSTRUCTIONS.to_string(),
            Some(Session { admin: true, .. }) => format!("{REGISTRY_INSTRUCTIONS}\n\n{RECORD_INSTRUCTIONS}"),
            Some(Session { admin: false, .. }) => RECORD_INSTRUCTIONS.to_string(),
        }
    }
}

impl Default for Charter {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerHandler for Charter {
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let span = tracing::info_span!(
            "mcp.tool",
            tool = %request.name,
            mcp.transport = if self.session.is_some() { "http" } else { "stdio" },
            user.id = self.session.as_ref().map(|session| tracing::field::display(session.principal.user_id)),
            mcp.admin = self.session.as_ref().is_none_or(|session| session.admin),
        );

        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .instrument(span)
            .await
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;

        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);

        // The tools depend on the caller's roles, so no other user may be served this list...
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools: self.tool_router.list_all(),
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(CacheScope::Private),
        })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router.get(name).cloned()
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("charter", env!("CARGO_PKG_VERSION")))
            .with_instructions(self.instructions())
    }
}

fn admin_role() -> String {
    laravel::config().section::<CharterConfig>().admin_role.clone()
}

/// Whether an error's message was written for the caller: a refusal with a client status, or one
/// of the application's own `laravel::Error::msg` messages, which actions use for bad input.
fn is_for_caller(error: &laravel::Error) -> bool {
    // The framework keeps the type behind `Error::msg` private, so compare it by name...
    error.status().is_client_error() || error.type_name() == laravel::Error::msg(String::new()).type_name()
}

fn current_context() -> Context {
    Context::current().expect("BUG: the MCP server must be created inside the application")
}

fn to_json(value: &impl Serialize) -> laravel::Result<Value> {
    Ok(serde_json::to_value(value)?)
}

/// Tool results must be JSON objects, so lists are wrapped under a key.
fn listing<T: Serialize>(key: &str, items: &[T]) -> laravel::Result<Value> {
    Ok(json!({ "count": items.len(), key: serde_json::to_value(items)? }))
}

fn message(text: impl Into<String>) -> laravel::Result<Value> {
    Ok(json!({ "message": text.into() }))
}
