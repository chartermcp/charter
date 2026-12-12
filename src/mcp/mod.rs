//! The MCP server: the same management operations as the console, offered to AI clients as tools.
//!
//! Tools only translate between MCP arguments and [`crate::actions`], so they obey the same rules as
//! the console. The server holds no transport or credentials: the `mcp:serve` command serves it over
//! stdio, and an HTTP transport can serve the same [`Charter`] once requests are authenticated.

use std::future::Future;

use laravel::context::Context;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ServerHandler, tool_handler};
use serde::Serialize;
use serde_json::{Value, json};

use crate::support::ledger::{self, Source};

mod config;
mod fields;
mod ledger_tools;
mod lookup;
mod permissions;
mod resources;
mod roles;
mod users;

/// The Charter MCP server.
#[derive(Clone)]
pub struct Charter {
    context: Context,
    tool_router: ToolRouter<Self>,
}

impl Charter {
    /// Build the server inside the running application, so tools can use the database.
    ///
    /// # Panics
    ///
    /// Panics outside the application.
    pub fn new() -> Self {
        ledger::source(Source::Mcp);

        Self {
            context: Context::current().expect("BUG: the MCP server must be created inside the application"),
            tool_router: Self::resources_router()
                + Self::fields_router()
                + Self::roles_router()
                + Self::permissions_router()
                + Self::users_router()
                + Self::ledger_router()
                + Self::config_router(),
        }
    }

    /// Run a tool in the application's context, turning errors into tool errors the model can read and act on.
    async fn run(&self, work: impl Future<Output = laravel::Result<Value>>) -> CallToolResult {
        match self.context.clone().scope(work).await {
            Ok(value) => CallToolResult::structured(value),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
        }
    }
}

impl Default for Charter {
    fn default() -> Self {
        Self::new()
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "charter",
    instructions = "\
Manage a Charter registry. A resource is a data collection exposed by the API, a field is a typed \
attribute, and a field is attached to a resource through a binding that holds its per-resource rules \
(required, validations, default). A role is granted permissions: one action (create, read, update, \
delete) on one resource, limited to named fields and optionally to rows that match filters. Users hold \
roles. Records can be addressed by id or by name (users by email). Every write is recorded in the \
ledger. Deleting a resource drops its data table, so confirm with the person you are helping first."
)]
impl ServerHandler for Charter {}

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
