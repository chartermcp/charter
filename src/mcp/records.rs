//! Record tools: list, read, create, update and delete the data of resources, authorized exactly
//! like `/v1` through [`Grant`]. Each tool's `resource` argument lists only the resources the
//! caller's roles may use it on, and a tool that would list none is left out.

use std::sync::Arc;

use laravel::http::StatusCode;
use laravel::str::Uuid;
use rmcp::handler::server::router::tool::{ToolRoute, ToolRouter};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, JsonObject};
use rmcp::tool;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Charter, message};
use crate::actions::records;
use crate::models::User;
use crate::support::api::authorized::{Caller, Grant, record_id};
use crate::support::api::document;
use crate::support::api::query::ListQuery;
use crate::support::api::write::{Mode, WriteFailure};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::Action;
use crate::support::ledger::{self, Source};
use crate::support::registry::{Registry, ResourceDef, Snapshot};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListRecords {
    /// The resource to list.
    resource: String,
    /// Filters keyed `field__operator`, such as `{"title__contains": "launch", "views__gte": 10}`. A
    /// bare field name means `eq`. Operators: eq, neq, gt, gte, lt, lte, in, nin, is_null, is_not_null,
    /// like, ilike, contains, starts_with, ends_with. `in` and `nin` take a list; `is_null` and
    /// `is_not_null` take true.
    filter: Option<Map<String, Value>>,
    /// A sortable field, `id`, `created_at` or `updated_at`; prefix with `-` to sort descending.
    sort: Option<String>,
    /// How many records to return, from 1 to 1000. Defaults to 100.
    limit: Option<i64>,
    /// How many records to skip. Defaults to 0.
    offset: Option<i64>,
    /// Only return these fields. Defaults to every field you may read.
    fields: Option<Vec<String>>,
    /// Return plaintext for sensitive fields you may read. Charter ignores this unless
    /// `CHARTER_REVEAL_SECRETS=true`. Defaults to false, which masks stored values.
    reveal: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetRecord {
    /// The resource the record belongs to.
    resource: String,
    /// The record id.
    id: String,
    /// Only return these fields. Defaults to every field you may read.
    fields: Option<Vec<String>>,
    /// Return plaintext for sensitive fields you may read. Charter ignores this unless
    /// `CHARTER_REVEAL_SECRETS=true`. Defaults to false, which masks stored values.
    reveal: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateRecord {
    /// The resource to add the record to.
    resource: String,
    /// The record's field values, keyed by field name.
    attributes: Map<String, Value>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateRecord {
    /// The resource the record belongs to.
    resource: String,
    /// The record id.
    id: String,
    /// The field values to change, keyed by field name. Fields left out keep their values.
    attributes: Map<String, Value>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteRecord {
    /// The resource the record belongs to.
    resource: String,
    /// The record id.
    id: String,
}

impl Charter {
    /// The record tools for a caller holding `role_ids` (sorted, without duplicates).
    pub(super) fn records_router(snapshot: &Snapshot, role_ids: &[Uuid]) -> ToolRouter<Self> {
        let routes = [
            (
                Action::Read,
                ToolRoute::new(Self::list_records_tool_attr(), Self::list_records),
            ),
            (
                Action::Read,
                ToolRoute::new(Self::get_record_tool_attr(), Self::get_record),
            ),
            (
                Action::Create,
                ToolRoute::new(Self::create_record_tool_attr(), Self::create_record),
            ),
            (
                Action::Update,
                ToolRoute::new(Self::update_record_tool_attr(), Self::update_record),
            ),
            (
                Action::Delete,
                ToolRoute::new(Self::delete_record_tool_attr(), Self::delete_record),
            ),
        ];

        let mut router = ToolRouter::new();

        for (action, mut route) in routes {
            let resources = granted(snapshot, action, role_ids);

            if !resources.is_empty() {
                route.attr.input_schema = Arc::new(offering(&route.attr.input_schema, &resources));
                router.add_route(route);
            }
        }

        router
    }

    #[tool(
        description = "List the records of a resource, with optional filters, sorting and paging. \
                       The result holds a page of records under `data` and the total under `meta`. \
                       Charter masks sensitive fields unless reveal is true and CHARTER_REVEAL_SECRETS=true.",
        annotations(read_only_hint = true)
    )]
    async fn list_records(&self, Parameters(input): Parameters<ListRecords>) -> CallToolResult {
        self.run(async {
            let resource = self.resource(&input.resource).await?;
            let query = ListQuery::builder()
                .filters(input.filter.as_ref())
                .map_err(rejected)?
                .sort(input.sort)
                .limit(input.limit)
                .offset(input.offset)
                .fields(input.fields)
                .reveal(input.reveal.unwrap_or(false));
            let access = self
                .grant(resource, Action::Read, false)?
                .list_with(query)
                .map_err(rejected)?;

            records::list(&access).await
        })
        .await
    }

    #[tool(
        description = "Show one record of a resource. Charter masks sensitive fields unless reveal is true \
                       and CHARTER_REVEAL_SECRETS=true.",
        annotations(read_only_hint = true)
    )]
    async fn get_record(&self, Parameters(input): Parameters<GetRecord>) -> CallToolResult {
        self.run(async {
            let resource = self.resource(&input.resource).await?;
            let id = record_id(&resource, &input.id).map_err(rejected)?;
            let query = fields_query(input.fields.as_deref(), input.reveal.unwrap_or(false));
            let access = self
                .grant(resource, Action::Read, true)?
                .show(id, Some(&query))
                .map_err(rejected)?;

            records::show(&access)
                .await?
                .ok_or_else(|| rejected(document::missing(&access.resource)))
        })
        .await
    }

    #[tool(
        description = "Create a record in a resource. Fields left out get their defaults.",
        annotations(destructive_hint = false)
    )]
    async fn create_record(&self, Parameters(input): Parameters<CreateRecord>) -> CallToolResult {
        self.run(async {
            let resource = self.resource(&input.resource).await?;
            let body = body(&resource, None, input.attributes);
            let access = self
                .grant(resource, Action::Create, false)?
                .write(Mode::Create, None, Some(&body))
                .await
                .map_err(write_failure)?;

            self.attribute_write().await?;

            records::create(&access).await?.map_err(rejected)
        })
        .await
    }

    #[tool(
        description = "Change some fields of a record. Fields left out keep their values.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn update_record(&self, Parameters(input): Parameters<UpdateRecord>) -> CallToolResult {
        self.run(async {
            let resource = self.resource(&input.resource).await?;
            let id = record_id(&resource, &input.id).map_err(rejected)?;
            let body = body(&resource, Some(id), input.attributes);
            let access = self
                .grant(resource, Action::Update, true)?
                .write(Mode::Patch, Some(id), Some(&body))
                .await
                .map_err(write_failure)?;

            self.attribute_write().await?;

            records::update(&access).await?.map_err(rejected)
        })
        .await
    }

    #[tool(
        description = "Delete a record. Its data is lost. Ask the person you are helping before calling this.",
        annotations(destructive_hint = true)
    )]
    async fn delete_record(&self, Parameters(input): Parameters<DeleteRecord>) -> CallToolResult {
        self.run(async {
            let resource = self.resource(&input.resource).await?;
            let id = record_id(&resource, &input.id).map_err(rejected)?;
            let access = self.grant(resource, Action::Delete, true)?.delete(id);
            self.attribute_write().await?;

            if records::delete(&access).await? {
                message(format!("Deleted {} record {id}.", access.resource.name))
            } else {
                Err(rejected(document::missing(&access.resource)))
            }
        })
        .await
    }

    async fn resource(&self, name: &str) -> laravel::Result<Arc<ResourceDef>> {
        let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;

        snapshot
            .enabled_resource(name)
            .ok_or_else(|| rejected(ApiError::not_found(format!("resource `{name}` does not exist"))))
    }

    fn grant(&self, resource: Arc<ResourceDef>, action: Action, single: bool) -> laravel::Result<Grant> {
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| laravel::Error::msg("record tools need an authenticated caller"))?;

        Grant::check(resource, action, Caller::of(&session.principal), single).map_err(rejected)
    }

    /// Attribute the record write that follows to this MCP caller.
    async fn attribute_write(&self) -> laravel::Result<()> {
        ledger::source(Source::Mcp);

        if let Some(session) = &self.session {
            let user = User::query()
                .filter(User::id.eq(session.principal.user_id))
                .first_or_fail()
                .await?;
            ledger::acting_as(&user).await?;
        }

        Ok(())
    }
}

/// The enabled resources on which `role_ids` hold `action`, by name.
fn granted(snapshot: &Snapshot, action: Action, role_ids: &[Uuid]) -> Vec<String> {
    let mut names = snapshot
        .resources()
        .filter(|resource| resource.enabled && (action == Action::Read || !resource.read_only))
        .filter(|resource| resource.grant(action, role_ids).is_some())
        .map(|resource| resource.name.clone())
        .collect::<Vec<_>>();

    names.sort();
    names
}

/// The tool's input schema with its `resource` argument limited to `resources`.
fn offering(schema: &JsonObject, resources: &[String]) -> JsonObject {
    let mut schema = schema.clone();

    if let Some(Value::Object(resource)) = schema
        .get_mut("properties")
        .and_then(|properties| properties.get_mut("resource"))
    {
        resource.insert("enum".into(), json!(resources));
    }

    schema
}

fn fields_query(fields: Option<&[String]>, reveal: bool) -> String {
    let mut query = form_urlencoded::Serializer::new(String::new());

    if let Some(fields) = fields {
        query.append_pair("fields", &fields.join(","));
    }

    if reveal {
        query.append_pair("reveal", "true");
    }

    query.finish()
}

/// The JSON:API document a `/v1` write would carry.
fn body(resource: &ResourceDef, id: Option<Uuid>, attributes: Map<String, Value>) -> Vec<u8> {
    let mut data = json!({ "type": resource.name, "attributes": attributes });

    if let Some(id) = id {
        data["id"] = json!(id);
    }

    json!({ "data": data }).to_string().into_bytes()
}

/// Turn the API's refusal into a tool error that reads like the API's error details and keeps the
/// status the API would answer with.
fn write_failure(failure: WriteFailure) -> laravel::Error {
    match failure {
        WriteFailure::Api(errors) => rejected(errors),
        WriteFailure::Server(error) => error,
    }
}

fn rejected(errors: impl Into<ApiErrors>) -> laravel::Error {
    let errors = errors.into();
    let status = errors
        .errors()
        .first()
        .map_or(StatusCode::BAD_REQUEST, |error| error.status);
    let details = errors
        .errors()
        .iter()
        .map(|error| error.detail.as_str())
        .collect::<Vec<_>>();

    laravel::abort_with(status, details.join("; "))
}
