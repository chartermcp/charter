//! The MCP tool surface over the [`kernel::db::Database`] port and the [`registry`]
//! validate-then-persist layer: `get_record`/`list_records` wrap the port
//! (gated on the addressed resource existing and being enabled, and on the
//! configured [`DatabaseService::mcp_role`]'s read permission — see
//! [`kernel::registry::authz`]), the schema-mutation tools wrap
//! `kernel::registry::{Resources, Fields, ResourceFields, Permissions}`.
//!
//! Filter, sort, and paging semantics must stay in sync with the HTTP query
//! grammar in `crates/server/src/http/list_query.rs`. Authorization semantics
//! (permission lookup, field projection, row filters) must stay in sync with
//! the HTTP data plane in `crates/server/src/services/resource/mod.rs`, both
//! built on the shared [`kernel::registry::authz`].

use std::borrow::Cow;
use std::sync::Arc;

use axum::Router;
use kernel::db::{Database, Record, ResourceField};
use kernel::registry::authz::{self, Action};
use kernel::registry::{Fields, Permissions, RegistryError, ResourceFields, Resources};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::ProtocolVersion;
use rmcp::transport::stdio;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, Json, ServerHandler, serve_server, tool, tool_handler, tool_router};
use serde_json::{Map, Value};
use uuid::Uuid;

pub(crate) mod dto;
mod errors;
pub(crate) mod query;

pub use dto::{
    AttachFieldParams, CreateFieldParams, CreateResourceParams, CreateWebhookParams,
    DeleteFieldParams, DeletePermissionParams, DeleteResourceParams, DeleteResult,
    DeleteWebhookParams, DetachFieldParams, FieldOut, FilterOp, FilterParam, GetRecordParams,
    GetRecordResult, GetUserParams, GetUserResult, GetWebhookParams, GetWebhookResult,
    GrantPermissionParams, ListRecordsParams, ListRecordsResult, ListResourceFieldsParams,
    ListResourceFieldsResult, ListUsersParams, ListUsersResult, ListWebhooksResult, PermissionOut,
    RecordOut, RelationParam, ResourceFieldOut, ResourceOut, SortDirection, SortParam,
    UpdateFieldParams, UpdateFieldResult, UpdatePermissionParams, UpdatePermissionResult,
    UpdateResourceFieldParams, UpdateResourceFieldResult, UpdateResourceParams,
    UpdateResourceResult, UserOut, ValueKind, WebhookOut,
};
use errors::{db_error, registry_error};
use query::{authorize_list_params, build_query};

/// Run after a tool changes resources, fields, or permissions.
type SchemaHook = Arc<dyn Fn() + Send + Sync>;

/// The MCP tool router, bound to a [`Database`] shared by every tool call.
#[derive(Clone)]
pub struct DatabaseService {
    db: Arc<dyn Database>,
    ledger: Option<Arc<dyn kernel::ledger::Ledger>>,
    on_schema_change: Option<SchemaHook>,
    strict: bool,
    mcp_role: Option<String>,
}

#[tool_router]
impl DatabaseService {
    /// Build a service over `db`, serving every protocol revision the SDK knows.
    ///
    /// Callers that honour `CHARTER_MCP_STRICT` pass [`crate::strict_from_env`]
    /// to [`Self::strict`]; callers that honour `CHARTER_MCP_ROLE` pass
    /// [`crate::role_from_env`] to [`Self::mcp_role`]. Until `mcp_role` is set,
    /// `get_record`/`list_records` refuse every call.
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self {
            db,
            ledger: None,
            on_schema_change: None,
            strict: false,
            mcp_role: None,
        }
    }

    /// Append ledger rows for schema and webhook mutations. Without this,
    /// tools still run; they just leave the audit trail empty.
    #[must_use]
    pub fn with_ledger(mut self, ledger: Arc<dyn kernel::ledger::Ledger>) -> Self {
        self.ledger = Some(ledger);
        self
    }

    /// Register a callback run after every successful schema mutation.
    ///
    /// These tools bypass the HTTP metadata handlers, so a host that caches
    /// resource metadata needs this to drop stale entries.
    #[must_use]
    pub fn on_schema_change(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_schema_change = Some(Arc::new(hook));
        self
    }

    /// Narrow the surface to protocol `2026-07-28`, rejecting older clients.
    ///
    /// Taken as an argument rather than read from the environment here so an
    /// integration test can exercise strict mode without mutating process env,
    /// which would race other parallel tests.
    #[must_use]
    pub const fn strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    /// Set the role `get_record`/`list_records` act as when checking
    /// permissions. `None` (the default) means those two tools refuse every
    /// call — MCP tool params carry no principal, so there is no default role
    /// to fall back to.
    ///
    /// Taken as an argument rather than read from the environment here so an
    /// integration test can set it without mutating process env, which would
    /// race other parallel tests.
    #[must_use]
    pub fn mcp_role(mut self, role: Option<String>) -> Self {
        self.mcp_role = role;
        self
    }

    /// The configured role, or the refusal `get_record`/`list_records` return
    /// when none is set.
    fn require_role(&self) -> Result<&str, ErrorData> {
        self.mcp_role.as_deref().ok_or_else(|| {
            ErrorData::invalid_params(
                "get_record/list_records need an acting role to check permissions against, and \
                 none is configured — set CHARTER_MCP_ROLE; MCP tool calls carry no per-request \
                 identity, so there is no default role to fall back to",
                None,
            )
        })
    }

    fn schema_changed(&self) {
        if let Some(hook) = &self.on_schema_change {
            hook();
        }
    }

    /// Operator from the HTTP admin gate when this task still carries it,
    /// otherwise the tool name. `None` when no ledger was attached.
    fn activity(&self, tool: &'static str) -> Option<kernel::ledger::Activity> {
        let ledger = self.ledger.as_ref()?;
        let subject = kernel::ledger::current_actor().unwrap_or_else(|| kernel::ledger::Entity {
            kind: "mcp".to_owned(),
            id: tool.to_owned(),
            label: None,
        });
        Some(kernel::ledger::Activity::new(
            Arc::clone(ledger),
            subject,
            "mcp",
        ))
    }

    fn resources(&self, tool: &'static str) -> Resources {
        let registry = Resources::new(Arc::clone(&self.db));
        match self.activity(tool) {
            Some(activity) => registry.with_activity(activity),
            None => registry,
        }
    }

    fn fields(&self, tool: &'static str) -> Fields {
        let registry = Fields::new(Arc::clone(&self.db));
        match self.activity(tool) {
            Some(activity) => registry.with_activity(activity),
            None => registry,
        }
    }

    fn bindings(&self, tool: &'static str) -> ResourceFields {
        let registry = ResourceFields::new(Arc::clone(&self.db));
        match self.activity(tool) {
            Some(activity) => registry.with_activity(activity),
            None => registry,
        }
    }

    fn permissions(&self, tool: &'static str) -> Permissions {
        let registry = Permissions::new(Arc::clone(&self.db));
        match self.activity(tool) {
            Some(activity) => registry.with_activity(activity),
            None => registry,
        }
    }

    /// Serve the tool surface over stdio until the client hangs up.
    ///
    /// stdout is the protocol channel here: anything written to it that isn't
    /// JSON-RPC corrupts the session, so this path must stay silent.
    pub async fn as_stdio(&self) -> std::io::Result<()> {
        let running = serve_server(self.clone(), stdio())
            .await
            .map_err(std::io::Error::other)?;

        running.waiting().await.map_err(std::io::Error::other)?;

        Ok(())
    }

    /// Build the router exposing the tool surface at `/mcp`.
    ///
    /// A fresh [`DatabaseService`] is built per session; they all share the one
    /// connection pool.
    pub fn to_http(&self) -> Router {
        let db = Arc::clone(&self.db);
        let ledger = self.ledger.clone();
        let on_schema_change = self.on_schema_change.clone();
        let strict = self.strict;
        let mcp_role = self.mcp_role.clone();

        // Default config only accepts `Host: localhost | 127.0.0.1 | ::1` (rmcp's
        // DNS-rebinding guard) — widen with `.with_allowed_hosts([..])` if this
        // needs to be reachable under a real hostname.
        let config = if strict {
            // Rejects clients that haven't negotiated 2026-07-28, so this must
            // stay paired with `supported_protocol_versions` also narrowing to
            // that version — otherwise a server would advertise versions its
            // own HTTP transport then refuses to serve.
            StreamableHttpServerConfig::default()
                .with_legacy_session_mode(false)
                .with_stateless_protocol_metadata_required(true)
        } else {
            StreamableHttpServerConfig::default()
        };

        let service = StreamableHttpService::new(
            move || {
                Ok(Self {
                    db: Arc::clone(&db),
                    ledger: ledger.clone(),
                    on_schema_change: on_schema_change.clone(),
                    strict,
                    mcp_role: mcp_role.clone(),
                })
            },
            Arc::new(LocalSessionManager::default()),
            config,
        );

        Router::new().nest_service("/mcp", service)
    }

    /// Fetch a single record from a resource by its UUID.
    ///
    /// Reads use the role set by `CHARTER_MCP_ROLE`: refuses if that role has no
    /// `read` permission on the resource, or if the permission's row filters
    /// reference a `claim` (MCP calls have no per-request identity, so a
    /// claim-based filter like "rows you own" always excludes the row).
    /// Soft-deleted records are treated as missing (`found: false`, not an error).
    #[tool(
        name = "get_record",
        annotations(title = "Get record", read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_record(
        &self,
        Parameters(params): Parameters<GetRecordParams>,
    ) -> Result<Json<GetRecordResult>, ErrorData> {
        let resource = require_enabled_resource(&self.db, &params.table).await?;
        let role = self.require_role()?;
        let permission = authz::pick_permission(&resource.permissions, role, Action::Read)
            .ok_or_else(|| forbidden(role, &params.table))?;
        let visible = authz::project_fields(&resource.fields, &permission.fields);
        if visible.is_empty() {
            return Err(forbidden(role, &params.table));
        }

        // MCP carries no per-request identity, so a claim-based row filter
        // (e.g. "rows you own") can never resolve — `MatchNone` reports the row
        // as missing rather than leaking one it can't actually scope.
        let scope = match authz::filters_to_db(permission.filters.as_ref(), None, &resource.fields)
        {
            authz::DbFilterOutcome::AllowAll => Vec::new(),
            authz::DbFilterOutcome::MatchNone => {
                return Ok(Json(GetRecordResult {
                    table: params.table,
                    found: false,
                    record: None,
                }));
            }
            authz::DbFilterOutcome::Filters(filters) => filters,
        };

        let record = self
            .db
            .get(&params.table, params.id, &scope)
            .await
            .map_err(|err| db_error(&params.table, &err))?;

        Ok(Json(GetRecordResult {
            table: params.table,
            found: record.is_some(),
            record: record.map(|r| RecordOut::from(project_record_data(r, &visible))),
        }))
    }

    /// List records from a resource, with optional filtering, sorting, and paging.
    ///
    /// Reads use the role set by `CHARTER_MCP_ROLE`: refuses if that role has no
    /// `read` permission on the resource, and returns an empty page if the
    /// permission's row filters reference a `claim` (MCP calls have no
    /// per-request identity, so a claim-based filter like "rows you own" always
    /// excludes every row it would otherwise match).
    /// Filters and sorts may only name fields in the role's permitted set;
    /// `sortable`/`searchable` match the HTTP list grammar, and `offset` is
    /// capped at 100000 the same way HTTP is.
    /// Soft-deleted records are never returned; results come back newest-first
    /// unless `sort` says otherwise.
    #[tool(
        name = "list_records",
        annotations(title = "List records", read_only_hint = true, idempotent_hint = true)
    )]
    async fn list_records(
        &self,
        Parameters(params): Parameters<ListRecordsParams>,
    ) -> Result<Json<ListRecordsResult>, ErrorData> {
        let ListRecordsParams {
            table,
            filters,
            sort,
            limit,
            offset,
        } = params;

        let resource = require_enabled_resource(&self.db, &table).await?;
        let role = self.require_role()?;
        let permission = authz::pick_permission(&resource.permissions, role, Action::Read)
            .ok_or_else(|| forbidden(role, &table))?;
        let visible = authz::project_fields(&resource.fields, &permission.fields);
        if visible.is_empty() {
            return Err(forbidden(role, &table));
        }

        // HTTP `list_query::parse` only accepts field names in the role's
        // allowed set. Do the same here *after* projection so a filter on a
        // hidden column is `invalid_params`, not a 0/N-row oracle.
        authorize_list_params(&filters, sort.as_ref(), &visible, &table)
            .map_err(|detail| ErrorData::invalid_params(detail, None))?;

        let mut query = build_query(filters, sort, limit, offset)
            .map_err(|detail| ErrorData::invalid_params(detail, None))?;

        // MCP carries no per-request identity, so a claim-based row filter
        // (e.g. "rows you own") can never resolve — `MatchNone` short-circuits
        // to an empty page rather than issuing a query that would return the
        // same empty result anyway.
        match authz::filters_to_db(permission.filters.as_ref(), None, &resource.fields) {
            authz::DbFilterOutcome::AllowAll => {}
            authz::DbFilterOutcome::MatchNone => {
                return Ok(Json(ListRecordsResult {
                    table,
                    returned: 0,
                    limit: query.limit,
                    offset: query.offset,
                    has_more: false,
                    records: Vec::new(),
                }));
            }
            authz::DbFilterOutcome::Filters(row_filters) => query.filters.extend(row_filters),
        }

        let records = self
            .db
            .list(&table, &query)
            .await
            .map_err(|err| db_error(&table, &err))?;

        let returned = records.len();
        Ok(Json(ListRecordsResult {
            table,
            returned,
            limit: query.limit,
            offset: query.offset,
            // No total is reported, so a full page is the cheapest honest signal
            // that another page may exist.
            has_more: i64::try_from(returned).is_ok_and(|n| n >= query.limit),
            records: records
                .into_iter()
                .map(|r| RecordOut::from(project_record_data(r, &visible)))
                .collect(),
        }))
    }

    /// Create a new resource (an API-exposed table).
    ///
    /// Starts with no fields and no permissions — follow up with `create_field`
    /// and `grant_permission` to shape it. `id`, `created_at`, and `updated_at`
    /// are assigned by the server and come back in the result; there's no
    /// parameter for them.
    #[tool(name = "create_resource", annotations(title = "Create resource"))]
    async fn create_resource(
        &self,
        Parameters(params): Parameters<CreateResourceParams>,
    ) -> Result<Json<ResourceOut>, ErrorData> {
        let row = self
            .resources("create_resource")
            .create(params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(ResourceOut::from(row)))
    }

    /// Update a resource's metadata.
    ///
    /// Only the fields present in the call are changed.
    #[tool(
        name = "update_resource",
        annotations(title = "Update resource", idempotent_hint = true)
    )]
    async fn update_resource(
        &self,
        Parameters(params): Parameters<UpdateResourceParams>,
    ) -> Result<Json<UpdateResourceResult>, ErrorData> {
        let id = resolve_resource_id(&self.db, &params.resource).await?;
        let row = self
            .resources("update_resource")
            .update(id, params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdateResourceResult {
            found: row.is_some(),
            resource: row.map(ResourceOut::from),
        }))
    }

    /// Delete a resource and drop its data table, destroying every record in it.
    ///
    /// This is irreversible: the resource's field bindings and permissions go,
    /// and so does the physical table holding its rows — there is no soft delete
    /// and no undo. Requires `confirm: true`.
    #[tool(
        name = "delete_resource",
        annotations(title = "Delete resource", destructive_hint = true)
    )]
    async fn delete_resource(
        &self,
        Parameters(params): Parameters<DeleteResourceParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        require_confirm(
            params.confirm,
            "delete_resource",
            "drops the resource's data table, destroying every record in it",
        )?;
        let id = resolve_resource_id(&self.db, &params.resource).await?;
        let deleted = self
            .resources("delete_resource")
            .delete(id)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }

    /// Define a reusable field.
    ///
    /// `enum` fields need a non-empty `enum_values`; `relation` fields need
    /// `relations`; every other type ignores both. The field starts unattached
    /// to any resource — follow up with `attach_field` to bind it, with
    /// per-resource rules, to one or more resources. `id`, `created_at`, and
    /// `updated_at` are assigned by the server and come back in the result;
    /// there's no parameter for them.
    #[tool(name = "create_field", annotations(title = "Create field"))]
    async fn create_field(
        &self,
        Parameters(params): Parameters<CreateFieldParams>,
    ) -> Result<Json<FieldOut>, ErrorData> {
        let row = self
            .fields("create_field")
            .create(params.into_input())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(FieldOut::from(row)))
    }

    /// Update a field's definition.
    ///
    /// Only the properties present in the call are changed. Validation runs
    /// against the field's *effective* type — its current type unless this
    /// call also changes `type`. Changing `type` is rejected while the field
    /// is bound to any resource.
    #[tool(
        name = "update_field",
        annotations(title = "Update field", idempotent_hint = true)
    )]
    async fn update_field(
        &self,
        Parameters(params): Parameters<UpdateFieldParams>,
    ) -> Result<Json<UpdateFieldResult>, ErrorData> {
        let field_id = params.field_id;
        let row = self
            .fields("update_field")
            .update(field_id, params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdateFieldResult {
            found: row.is_some(),
            field: row.map(FieldOut::from),
        }))
    }

    /// Delete a field definition, discarding its type and settings for good.
    ///
    /// Refused while the field is still attached to any resource — detach it
    /// from every resource first with `detach_field`. Records that already hold
    /// a value under this key keep it: nothing strips it from their stored data,
    /// it just stops being part of any resource's schema. Requires
    /// `confirm: true`.
    #[tool(
        name = "delete_field",
        annotations(title = "Delete field", destructive_hint = true)
    )]
    async fn delete_field(
        &self,
        Parameters(params): Parameters<DeleteFieldParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        require_confirm(
            params.confirm,
            "delete_field",
            "discards the field definition, including its type, labels, enum values, and relation \
             target",
        )?;
        let deleted = self
            .fields("delete_field")
            .delete(params.field_id)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }

    /// List the fields attached to a resource, with their per-resource rules.
    #[tool(
        name = "list_resource_fields",
        annotations(
            title = "List resource fields",
            read_only_hint = true,
            idempotent_hint = true
        )
    )]
    async fn list_resource_fields(
        &self,
        Parameters(params): Parameters<ListResourceFieldsParams>,
    ) -> Result<Json<ListResourceFieldsResult>, ErrorData> {
        let fields = ResourceFields::new(Arc::clone(&self.db))
            .list(&params.resource)
            .await
            .map_err(registry_error)?;
        Ok(Json(ListResourceFieldsResult {
            found: fields.is_some(),
            fields: fields
                .unwrap_or_default()
                .into_iter()
                .map(ResourceFieldOut::from)
                .collect(),
        }))
    }

    /// Attach an existing field definition to a resource, with per-resource
    /// rules.
    ///
    /// This creates a new binding row (its own `id`, `created_at`, and
    /// `updated_at`, assigned by the server — there's no parameter for them).
    /// `required`, `sortable`, `searchable`, and `unique` all default to
    /// `false` when omitted.
    #[tool(name = "attach_field", annotations(title = "Attach field"))]
    async fn attach_field(
        &self,
        Parameters(params): Parameters<AttachFieldParams>,
    ) -> Result<Json<ResourceFieldOut>, ErrorData> {
        let resource = params.resource.clone();
        let row = self
            .bindings("attach_field")
            .attach(&resource, params.into_input())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(ResourceFieldOut::from(row)))
    }

    /// Update the per-resource rules on a resource↔field binding.
    ///
    /// Only the properties present in the call are changed.
    #[tool(
        name = "update_resource_field",
        annotations(title = "Update resource field", idempotent_hint = true)
    )]
    async fn update_resource_field(
        &self,
        Parameters(params): Parameters<UpdateResourceFieldParams>,
    ) -> Result<Json<UpdateResourceFieldResult>, ErrorData> {
        let resource = params.resource.clone();
        let field = params.field.clone();
        let row = self
            .bindings("update_resource_field")
            .update(&resource, &field, params.into_input())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdateResourceFieldResult {
            found: row.is_some(),
            field: row.map(ResourceFieldOut::from),
        }))
    }

    /// Detach a field from a resource, dropping this resource's rules for it.
    ///
    /// The `required`, `sortable`, `searchable`, `unique`, default, and
    /// validation settings this resource had for the field are gone — reattaching
    /// starts from defaults. The field definition itself, any other resource it's
    /// attached to, and the values already stored under this key in existing
    /// records are all untouched; the key just stops being part of this
    /// resource's schema. Requires `confirm: true`.
    #[tool(
        name = "detach_field",
        annotations(title = "Detach field", destructive_hint = true)
    )]
    async fn detach_field(
        &self,
        Parameters(params): Parameters<DetachFieldParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        require_confirm(
            params.confirm,
            "detach_field",
            "drops this resource's rules for the field and the field's database index",
        )?;
        let deleted = self
            .bindings("detach_field")
            .detach(&params.resource, &params.field)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }

    /// Grant a role permission to perform an action on a resource.
    ///
    /// `role` is free text — there is no roles table, so this is the create
    /// verb for permissions rather than `create_permission`. `id`,
    /// `created_at`, and `updated_at` are assigned by the server and come
    /// back in the result; there's no parameter for them.
    #[tool(name = "grant_permission", annotations(title = "Grant permission"))]
    async fn grant_permission(
        &self,
        Parameters(params): Parameters<GrantPermissionParams>,
    ) -> Result<Json<PermissionOut>, ErrorData> {
        let resource_id = resolve_resource_id(&self.db, &params.resource).await?;
        let row = self
            .permissions("grant_permission")
            .create(params.into_input(resource_id))
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(PermissionOut::from(row)))
    }

    /// Update an existing permission grant.
    ///
    /// Only the properties present in the call are changed.
    #[tool(
        name = "update_permission",
        annotations(title = "Update permission", idempotent_hint = true)
    )]
    async fn update_permission(
        &self,
        Parameters(params): Parameters<UpdatePermissionParams>,
    ) -> Result<Json<UpdatePermissionResult>, ErrorData> {
        let permission_id = params.permission_id;
        let row = self
            .permissions("update_permission")
            .update(permission_id, params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdatePermissionResult {
            found: row.is_some(),
            permission: row.map(PermissionOut::from),
        }))
    }

    /// Revoke a permission grant, taking the access away from everyone with that
    /// role.
    ///
    /// The grant's field list, row filters, and checks are discarded, so
    /// restoring it means rebuilding them with `grant_permission`. No records are
    /// touched. Requires `confirm: true`.
    #[tool(
        name = "delete_permission",
        annotations(title = "Delete permission", destructive_hint = true)
    )]
    async fn delete_permission(
        &self,
        Parameters(params): Parameters<DeletePermissionParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        require_confirm(
            params.confirm,
            "delete_permission",
            "discards the grant's field list, row filters, and checks, and takes the access away \
             from every caller holding the role",
        )?;
        let deleted = self
            .permissions("delete_permission")
            .delete(params.permission_id)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }

    /// List outbound webhook subscriptions, ordered by name.
    #[tool(
        name = "list_webhooks",
        annotations(title = "List webhooks", read_only_hint = true, idempotent_hint = true)
    )]
    async fn list_webhooks(&self) -> Result<Json<ListWebhooksResult>, ErrorData> {
        let webhooks = kernel::db::Webhooks::new(Arc::clone(&self.db))
            .list()
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("query against \"webhooks\" failed: {err}"), None)
            })?;
        Ok(Json(ListWebhooksResult {
            webhooks: webhooks.into_iter().map(WebhookOut::from).collect(),
        }))
    }

    /// Fetch one webhook by id.
    #[tool(
        name = "get_webhook",
        annotations(title = "Get webhook", read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_webhook(
        &self,
        Parameters(params): Parameters<GetWebhookParams>,
    ) -> Result<Json<GetWebhookResult>, ErrorData> {
        let row = kernel::db::Webhooks::new(Arc::clone(&self.db))
            .get(params.webhook_id)
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("query against \"webhooks\" failed: {err}"), None)
            })?;
        Ok(Json(GetWebhookResult {
            found: row.is_some(),
            webhook: row.map(WebhookOut::from),
        }))
    }

    /// Create an outbound webhook subscription.
    ///
    /// `url` must start with `http://` or `https://`. `name` must be unique.
    /// `id`, `created_at`, and `updated_at` are assigned by the server and
    /// come back in the result; there's no parameter for them.
    #[tool(name = "create_webhook", annotations(title = "Create webhook"))]
    async fn create_webhook(
        &self,
        Parameters(params): Parameters<CreateWebhookParams>,
    ) -> Result<Json<WebhookOut>, ErrorData> {
        if !(params.url.starts_with("http://") || params.url.starts_with("https://")) {
            return Err(ErrorData::invalid_params(
                "url must start with http:// or https://",
                None,
            ));
        }
        let row = kernel::db::Webhooks::new(Arc::clone(&self.db))
            .create(kernel::db::CreateWebhook {
                name: params.name,
                url: params.url,
                event_pattern: params.event_pattern,
                enabled: params.enabled,
                headers: params.headers,
                retry_config: params.retry_config,
                field_ids: params.field_ids,
            })
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("query against \"webhooks\" failed: {err}"), None)
            })?;
        if let Some(activity) = self.activity("create_webhook") {
            activity
                .record(
                    "webhook.created",
                    kernel::ledger::Entity {
                        kind: "webhook".to_owned(),
                        id: row.id.to_string(),
                        label: Some(row.name.clone()),
                    },
                    serde_json::json!({
                        "after": {
                            "id": row.id,
                            "name": row.name,
                            "url": row.url,
                            "eventPattern": row.event_pattern,
                            "enabled": row.enabled,
                        }
                    }),
                )
                .await;
        }
        Ok(Json(WebhookOut::from(row)))
    }

    /// Delete a webhook subscription and stop delivering events to it.
    ///
    /// Its URL, headers, retry policy, and field filter are discarded, so
    /// restoring it means rebuilding them with `create_webhook`. Deliveries
    /// already queued for it are dropped when they run. Requires `confirm: true`.
    #[tool(
        name = "delete_webhook",
        annotations(title = "Delete webhook", destructive_hint = true)
    )]
    async fn delete_webhook(
        &self,
        Parameters(params): Parameters<DeleteWebhookParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        require_confirm(
            params.confirm,
            "delete_webhook",
            "discards the subscription's URL, headers, retry policy, and field filter, and stops \
             every future delivery to it",
        )?;
        let deleted = kernel::db::Webhooks::new(Arc::clone(&self.db))
            .delete(params.webhook_id)
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("query against \"webhooks\" failed: {err}"), None)
            })?;
        if deleted {
            if let Some(activity) = self.activity("delete_webhook") {
                activity
                    .record(
                        "webhook.deleted",
                        kernel::ledger::Entity {
                            kind: "webhook".to_owned(),
                            id: params.webhook_id.to_string(),
                            label: None,
                        },
                        serde_json::json!({ "before": { "id": params.webhook_id } }),
                    )
                    .await;
            }
        }
        Ok(Json(DeleteResult { deleted }))
    }

    /// List auth users (id, email, name, role), newest-created first. Does
    /// not return credentials.
    #[tool(
        name = "list_users",
        annotations(title = "List users", read_only_hint = true, idempotent_hint = true)
    )]
    async fn list_users(
        &self,
        Parameters(params): Parameters<ListUsersParams>,
    ) -> Result<Json<ListUsersResult>, ErrorData> {
        let limit = params.limit.unwrap_or(100).clamp(1, 1000);
        let offset = params.offset.unwrap_or(0).max(0);
        let users = kernel::db::auth::Users::new(Arc::clone(&self.db))
            .list(limit, offset)
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("query against \"users\" failed: {err}"), None)
            })?;
        Ok(Json(ListUsersResult {
            users: users.into_iter().map(UserOut::from).collect(),
        }))
    }

    /// Fetch one auth user by id.
    #[tool(
        name = "get_user",
        annotations(title = "Get user", read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_user(
        &self,
        Parameters(params): Parameters<GetUserParams>,
    ) -> Result<Json<GetUserResult>, ErrorData> {
        let row = kernel::db::auth::Users::new(Arc::clone(&self.db))
            .get(params.user_id)
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("query against \"users\" failed: {err}"), None)
            })?;
        Ok(Json(GetUserResult {
            found: row.is_some(),
            user: row.map(UserOut::from),
        }))
    }
}

// `tool_handler` generates the rest of this impl, and one of the methods it
// writes has no await in it. Nothing here can change that short of an rmcp
// release.
#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(
    name = "charter",
    instructions = "Manage a Charter-backed API's schema and data. Use get_record/list_records \
                    to read rows, and the create/update/delete tools for resources, fields, and \
                    permissions to shape which tables and columns the REST API exposes and who \
                    can act on them."
)]
impl ServerHandler for DatabaseService {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        protocol_versions(self.strict)
    }
}

/// Strict mode narrows to `2026-07-28` only. This must stay paired with
/// [`DatabaseService::to_http`] turning on `stateless_protocol_metadata_required`
/// — rmcp clients negotiated below that version don't attach the per-request
/// metadata it demands, so advertising older versions here would let them
/// negotiate a version the transport then rejects.
const fn protocol_versions(strict: bool) -> Cow<'static, [ProtocolVersion]> {
    if strict {
        Cow::Borrowed(&[ProtocolVersion::V_2026_07_28])
    } else {
        Cow::Borrowed(ProtocolVersion::KNOWN_VERSIONS)
    }
}

/// Which plane of the API a tool belongs to.
///
/// Display grouping only — the protocol has no notion of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToolGroup {
    /// Shapes the API: resources, relations, roles, permissions.
    Schema,
    /// Reads and writes rows.
    Data,
    /// Keys, exports, everything operational.
    Admin,
}

impl ToolGroup {
    /// The lowercase label used when listing tools.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Schema => "schema",
            Self::Data => "data",
            Self::Admin => "admin",
        }
    }
}

/// One registered tool, reduced to what a listing needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInfo {
    pub name: String,
    pub group: ToolGroup,
}

/// Every tool the server registers, grouped and ordered for display.
///
/// The tool router is the source of truth, so callers can't advertise a surface
/// the server doesn't actually serve.
#[must_use]
pub fn tools() -> Vec<ToolInfo> {
    // `list_all` already sorts by name; the stable sort below only regroups.
    let mut tools: Vec<ToolInfo> = DatabaseService::tool_router()
        .list_all()
        .into_iter()
        .map(|tool| ToolInfo {
            group: group_of(&tool.name),
            name: tool.name.into_owned(),
        })
        .collect();

    tools.sort_by_key(|tool| tool.group);
    tools
}

/// Assign a tool to its display group.
///
/// Listed by name rather than derived from a prefix because the verb doesn't
/// determine the plane: `create_resource` shapes the schema, `create_record`
/// writes data. Unknown names fall to [`ToolGroup::Data`].
fn group_of(name: &str) -> ToolGroup {
    match name {
        // No `create_role` (role is a free-text column, not a table) or
        // `create_relation` (covered by `create_field`'s `relations` param).
        "create_resource"
        | "update_resource"
        | "delete_resource"
        | "create_field"
        | "update_field"
        | "delete_field"
        | "list_resource_fields"
        | "attach_field"
        | "update_resource_field"
        | "detach_field"
        | "grant_permission"
        | "update_permission"
        | "delete_permission"
        | "list_webhooks"
        | "get_webhook"
        | "create_webhook"
        | "delete_webhook" => ToolGroup::Schema,
        "create_api_key" | "export_definition" | "list_users" | "get_user" => ToolGroup::Admin,
        _ => ToolGroup::Data,
    }
}

/// Reject `get_record`/`list_records` against a resource that doesn't exist or
/// is disabled; on success, return its fields and permissions so the caller
/// doesn't need a second lookup to authorize the read.
///
/// The HTTP data plane 404s a disabled resource (`resource_context` in the
/// `server` crate), so this raw-table read path must refuse it too, instead of
/// bypassing the registry's authorization model entirely. Missing and disabled
/// get the same message, matching the HTTP behaviour of not letting a caller
/// tell the two apart.
///
/// The HTTP data plane caches this lookup (`middleware::resource_cache`); this
/// runs it fresh per MCP call instead. That's an accepted cost, not a gap —
/// resource metadata rarely changes mid-session, and every tool call is
/// already a full request round trip.
async fn require_enabled_resource(
    db: &Arc<dyn Database>,
    table: &str,
) -> Result<kernel::db::ResourceWithRelations, ErrorData> {
    let found = kernel::db::Resources::new(Arc::clone(db))
        .find(table)
        .await
        .map_err(|err| registry_error(RegistryError::from(err)))?;

    match found {
        Some(found) if found.resource.enabled => Ok(found),
        Some(_) | None => Err(ErrorData::invalid_params(
            format!("no such resource: {table:?}"),
            None,
        )),
    }
}

/// Refuse a destructive tool call that wasn't explicitly confirmed. `effect`
/// completes "this tool ..." and is quoted back so the caller knows what it
/// would be agreeing to.
fn require_confirm(confirm: bool, tool: &str, effect: &str) -> Result<(), ErrorData> {
    if confirm {
        return Ok(());
    }
    Err(ErrorData::invalid_params(
        format!(
            "{tool} {effect}, and was called with `confirm: false`. Pass `confirm: true` to go \
             ahead, or leave the call out."
        ),
        None,
    ))
}

/// The refusal `get_record`/`list_records` return when `role` has no read
/// permission on `table`, or that permission projects no visible fields.
fn forbidden(role: &str, table: &str) -> ErrorData {
    ErrorData::invalid_params(format!("role {role:?} may not read {table:?}"), None)
}

/// Strip `record.data` down to `visible`'s field names, mirroring the field
/// projection the HTTP data plane applies via `to_resource_object`.
fn project_record_data(mut record: Record, visible: &[ResourceField]) -> Record {
    let source = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    let mut projected = Map::new();
    for field in visible {
        if let Some(v) = source.get(&field.name) {
            projected.insert(field.name.clone(), v.clone());
        }
    }
    record.data = Value::Object(projected);
    record
}

/// Resolve a resource name-or-UUID into its id via [`kernel::db::Resources::find`],
/// which accepts either form.
async fn resolve_resource_id(db: &Arc<dyn Database>, id_or_name: &str) -> Result<Uuid, ErrorData> {
    let found = kernel::db::Resources::new(Arc::clone(db))
        .find(id_or_name)
        .await
        .map_err(|err| registry_error(RegistryError::from(err)))?;

    found
        .map(|found| found.resource.id)
        .ok_or_else(|| ErrorData::invalid_params(format!("no such resource: {id_or_name:?}"), None))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::Utc;
    use kernel::db::{
        Database, DatabaseError, DatabaseResult, DbFilter, DbListQuery, PermissionRow, Record,
        ResourceField, ResourceRow, Transaction,
    };
    use rmcp::handler::server::wrapper::Parameters;
    use rmcp::model::{ErrorCode, ProtocolVersion};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{
        DatabaseService, DeleteResourceParams, FilterOp, FilterParam, GetRecordParams,
        ListRecordsParams, ToolGroup, group_of, protocol_versions, require_enabled_resource, tools,
    };

    /// An in-memory [`Database`] standing in for Postgres, just enough to
    /// drive `kernel::db::Resources::find`'s fixed queries and the direct
    /// `get`/`list` calls `get_record`/`list_records` make.
    #[derive(Clone, Default)]
    struct FakeDb {
        resources: Vec<ResourceRow>,
        fields: Vec<ResourceField>,
        permissions: Vec<PermissionRow>,
        records: Vec<Record>,
    }

    impl FakeDb {
        fn with_resource(resource: ResourceRow) -> Self {
            Self {
                resources: vec![resource],
                ..Self::default()
            }
        }

        fn with_resource_and_record(resource: ResourceRow, record: Record) -> Self {
            Self {
                resources: vec![resource],
                records: vec![record],
                ..Self::default()
            }
        }

        #[must_use]
        fn fields(mut self, fields: Vec<ResourceField>) -> Self {
            self.fields = fields;
            self
        }

        #[must_use]
        fn permissions(mut self, permissions: Vec<PermissionRow>) -> Self {
            self.permissions = permissions;
            self
        }
    }

    fn resource_row(name: &str, enabled: bool) -> ResourceRow {
        let now = Utc::now();
        ResourceRow {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            description: None,
            enabled,
            read_only: false,
            allow_anonymous_access: false,
            created_at: now,
            updated_at: now,
        }
    }

    fn record(data: Value) -> Record {
        let now = Utc::now();
        Record {
            id: Uuid::new_v4(),
            created_at: now,
            updated_at: now,
            deleted_at: None,
            data,
        }
    }

    fn field_row(resource_id: Uuid, name: &str) -> ResourceField {
        let now = Utc::now();
        ResourceField {
            id: Uuid::new_v4(),
            field_id: Uuid::new_v4(),
            resource_id,
            name: name.to_owned(),
            field_type: "string".to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// A `read` permission for `role`, granting `fields` and optionally
    /// scoped by `filters`.
    fn read_permission(
        resource_id: Uuid,
        role: &str,
        fields: Value,
        filters: Option<Value>,
    ) -> PermissionRow {
        let now = Utc::now();
        PermissionRow {
            id: Uuid::new_v4(),
            resource_id,
            role: role.to_owned(),
            action: "read".to_owned(),
            fields,
            filters,
            checks: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn unscoped(scope: &[DbFilter], method: &str) -> DatabaseResult<()> {
        if scope.is_empty() {
            Ok(())
        } else {
            Err(DatabaseError::Internal(format!(
                "FakeDb: {method} cannot evaluate a row scope"
            )))
        }
    }

    #[async_trait::async_trait]
    impl Database for FakeDb {
        fn dialect(&self) -> kernel::db::Dialect {
            kernel::db::Dialect::Postgres
        }

        async fn ping(&self) -> DatabaseResult<()> {
            Ok(())
        }

        async fn insert(&self, _table: &str, _data: &Value) -> DatabaseResult<Record> {
            Err(DatabaseError::Internal(
                "FakeDb: insert not supported".to_owned(),
            ))
        }

        async fn get(
            &self,
            _table: &str,
            id: Uuid,
            scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            // No SQL engine here, so a scope would be silently ignored — fail
            // loudly instead of letting a test pass on unenforced scoping.
            unscoped(scope, "get")?;
            Ok(self.records.iter().find(|r| r.id == id).cloned())
        }

        async fn list(&self, _table: &str, _query: &DbListQuery) -> DatabaseResult<Vec<Record>> {
            Ok(self.records.clone())
        }

        async fn list_by_ids(
            &self,
            _table: &str,
            ids: &[Uuid],
            scope: &[DbFilter],
        ) -> DatabaseResult<Vec<Record>> {
            unscoped(scope, "list_by_ids")?;
            Ok(self
                .records
                .iter()
                .filter(|r| ids.contains(&r.id))
                .cloned()
                .collect())
        }

        async fn count(&self, _table: &str, _filter: Option<&DbListQuery>) -> DatabaseResult<i64> {
            Ok(i64::try_from(self.records.len()).unwrap_or(0))
        }

        async fn update(
            &self,
            _table: &str,
            _id: Uuid,
            _data: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            Err(DatabaseError::Internal(
                "FakeDb: update not supported".to_owned(),
            ))
        }

        async fn delete(
            &self,
            _table: &str,
            _id: Uuid,
            _scope: &[DbFilter],
        ) -> DatabaseResult<bool> {
            Err(DatabaseError::Internal(
                "FakeDb: delete not supported".to_owned(),
            ))
        }

        async fn scope_admits(
            &self,
            _candidate: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<bool> {
            Err(DatabaseError::Internal(
                "FakeDb: scope_admits not supported".to_owned(),
            ))
        }

        // Mirrors the fixed SQL `kernel::db::Resources::find` issues, just enough to
        // resolve a resource by name or id plus its fields and permissions.
        async fn execute(&self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>> {
            if sql.contains("FROM metadata_resource_fields rf") {
                let resource_id = params
                    .first()
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok());
                return Ok(self
                    .fields
                    .iter()
                    .filter(|f| Some(f.resource_id) == resource_id)
                    .map(|f| serde_json::to_value(f).expect("ResourceField serializes"))
                    .collect());
            }
            if sql.contains("FROM metadata_permissions p") {
                let resource_id = params
                    .first()
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok());
                return Ok(self
                    .permissions
                    .iter()
                    .filter(|p| Some(p.resource_id) == resource_id)
                    .map(|p| serde_json::to_value(p).expect("PermissionRow serializes"))
                    .collect());
            }
            if sql.contains("FROM metadata_resources r WHERE r.name") {
                let name = params.first().and_then(Value::as_str).unwrap_or_default();
                return Ok(self
                    .resources
                    .iter()
                    .find(|r| r.name == name)
                    .map(|r| vec![serde_json::to_value(r).expect("ResourceRow serializes")])
                    .unwrap_or_default());
            }
            if sql.contains("FROM metadata_resources r WHERE r.id") {
                let id = params
                    .first()
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok());
                return Ok(id
                    .and_then(|id| self.resources.iter().find(|r| r.id == id))
                    .map(|r| vec![serde_json::to_value(r).expect("ResourceRow serializes")])
                    .unwrap_or_default());
            }
            Err(DatabaseError::Internal(format!(
                "FakeDb: unhandled query {sql:?}"
            )))
        }

        async fn begin(&self) -> DatabaseResult<Box<dyn Transaction>> {
            Err(DatabaseError::Internal(
                "FakeDb: transactions not supported".to_owned(),
            ))
        }
    }

    fn service_over(db: FakeDb) -> DatabaseService {
        DatabaseService::new(Arc::new(db))
    }

    /// [`service_over`] plus a configured `mcp_role`, for the read-tool tests
    /// that exercise permission/field/row-filter enforcement.
    fn service_over_with_role(db: FakeDb, role: &str) -> DatabaseService {
        service_over(db).mcp_role(Some(role.to_owned()))
    }

    #[tokio::test]
    async fn require_enabled_resource_passes_for_an_enabled_resource() {
        let db: Arc<dyn Database> = Arc::new(FakeDb::with_resource(resource_row("widgets", true)));
        assert!(require_enabled_resource(&db, "widgets").await.is_ok());
    }

    #[tokio::test]
    async fn require_enabled_resource_rejects_a_disabled_resource() {
        let db: Arc<dyn Database> = Arc::new(FakeDb::with_resource(resource_row("widgets", false)));
        let err = require_enabled_resource(&db, "widgets")
            .await
            .expect_err("disabled resource must be rejected");
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn require_enabled_resource_rejects_a_nonexistent_resource() {
        let db: Arc<dyn Database> = Arc::new(FakeDb::default());
        let err = require_enabled_resource(&db, "ghosts")
            .await
            .expect_err("nonexistent resource must be rejected");
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn get_record_rejects_a_disabled_resource() {
        let service = service_over(FakeDb::with_resource(resource_row("widgets", false)));
        let result = service
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: Uuid::new_v4(),
            }))
            .await;
        assert!(result.is_err(), "disabled resource must not be readable");
    }

    #[tokio::test]
    async fn get_record_rejects_a_nonexistent_resource() {
        let service = service_over(FakeDb::default());
        let result = service
            .get_record(Parameters(GetRecordParams {
                table: "ghosts".to_owned(),
                id: Uuid::new_v4(),
            }))
            .await;
        assert!(result.is_err(), "nonexistent resource must not be readable");
    }

    #[tokio::test]
    async fn get_record_reads_through_for_an_enabled_resource_with_a_granted_role() {
        let resource = resource_row("widgets", true);
        let target = record(json!({ "name": "Widget" }));
        let db = FakeDb::with_resource_and_record(resource.clone(), target.clone())
            .fields(vec![field_row(resource.id, "name")])
            .permissions(vec![read_permission(
                resource.id,
                "user",
                json!(["name"]),
                None,
            )]);
        let result = service_over_with_role(db, "user")
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: target.id,
            }))
            .await
            .expect("granted role can read");
        assert!(result.0.found);
    }

    #[tokio::test]
    async fn get_record_refuses_when_no_role_is_configured() {
        let resource = resource_row("widgets", true);
        let target = record(json!({ "name": "Widget" }));
        let db = FakeDb::with_resource_and_record(resource.clone(), target.clone())
            .fields(vec![field_row(resource.id, "name")])
            .permissions(vec![read_permission(
                resource.id,
                "user",
                json!(["name"]),
                None,
            )]);
        // `service_over`, not `service_over_with_role` — `CHARTER_MCP_ROLE`
        // unset (no `.mcp_role(..)` call) must refuse, not fall through to an
        // unfiltered read.
        let result = service_over(db)
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: target.id,
            }))
            .await;
        let Err(err) = result else {
            panic!("no configured role must be refused")
        };
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn get_record_refuses_when_the_role_has_no_read_permission() {
        let resource = resource_row("widgets", true);
        let target = record(json!({ "name": "Widget" }));
        // No permissions granted at all for "user" — this is the exact bypass
        // audit finding H4 flagged: an MCP caller must not read through when
        // the role has no matching permission.
        let db = FakeDb::with_resource_and_record(resource, target.clone());
        let result = service_over_with_role(db, "user")
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: target.id,
            }))
            .await;
        let Err(err) = result else {
            panic!("a role with no read permission must be refused")
        };
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn get_record_refuses_when_the_permission_grants_no_fields() {
        let resource = resource_row("widgets", true);
        let target = record(json!({ "name": "Widget" }));
        let db = FakeDb::with_resource_and_record(resource.clone(), target.clone())
            .fields(vec![field_row(resource.id, "name")])
            .permissions(vec![read_permission(resource.id, "user", json!([]), None)]);
        let result = service_over_with_role(db, "user")
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: target.id,
            }))
            .await;
        let Err(err) = result else {
            panic!("an empty field grant must be refused, not returned empty")
        };
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn get_record_projects_only_the_permitted_fields() {
        let resource = resource_row("widgets", true);
        let target = record(json!({ "name": "Widget", "secret": "shh" }));
        let db = FakeDb::with_resource_and_record(resource.clone(), target.clone())
            .fields(vec![
                field_row(resource.id, "name"),
                field_row(resource.id, "secret"),
            ])
            .permissions(vec![read_permission(
                resource.id,
                "user",
                json!(["name"]),
                None,
            )]);
        let result = service_over_with_role(db, "user")
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: target.id,
            }))
            .await
            .expect("granted role can read");
        let data = &result.0.record.expect("record found").data;
        assert_eq!(data.get("name").and_then(Value::as_str), Some("Widget"));
        assert!(
            data.get("secret").is_none(),
            "field not in the permission's `fields` must not be returned: {data:?}"
        );
    }

    /// The regression guard for the previous behavior this task fixes: a
    /// permission's row `filters` referencing a `claim` can never resolve over
    /// MCP (no per-request identity), so the row is reported not-found rather
    /// than leaked — same 404-not-403 discipline as the HTTP data plane.
    #[tokio::test]
    async fn get_record_fails_closed_on_a_claim_based_row_filter() {
        let resource = resource_row("widgets", true);
        let target = record(json!({ "name": "Widget", "owner_id": Uuid::new_v4().to_string() }));
        let db = FakeDb::with_resource_and_record(resource.clone(), target.clone())
            .fields(vec![
                field_row(resource.id, "name"),
                field_row(resource.id, "owner_id"),
            ])
            .permissions(vec![read_permission(
                resource.id,
                "user",
                json!(["name", "owner_id"]),
                Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
            )]);
        let result = service_over_with_role(db, "user")
            .get_record(Parameters(GetRecordParams {
                table: "widgets".to_owned(),
                id: target.id,
            }))
            .await
            .expect("resource/role/permission are all valid — only the row is excluded");
        assert!(
            !result.0.found,
            "a claim-based row filter must exclude the row over MCP"
        );
    }

    #[tokio::test]
    async fn list_records_rejects_a_disabled_resource() {
        let service = service_over(FakeDb::with_resource(resource_row("widgets", false)));
        let result = service
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await;
        assert!(result.is_err(), "disabled resource must not be listable");
    }

    #[tokio::test]
    async fn list_records_rejects_a_nonexistent_resource() {
        let service = service_over(FakeDb::default());
        let result = service
            .list_records(Parameters(ListRecordsParams {
                table: "ghosts".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await;
        assert!(result.is_err(), "nonexistent resource must not be listable");
    }

    #[tokio::test]
    async fn list_records_reads_through_for_an_enabled_resource_with_a_granted_role() {
        let resource = resource_row("widgets", true);
        let db =
            FakeDb::with_resource_and_record(resource.clone(), record(json!({ "name": "Widget" })))
                .fields(vec![field_row(resource.id, "name")])
                .permissions(vec![read_permission(
                    resource.id,
                    "user",
                    json!(["name"]),
                    None,
                )]);
        let result = service_over_with_role(db, "user")
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await
            .expect("granted role can list");
        assert_eq!(result.0.returned, 1);
    }

    #[tokio::test]
    async fn list_records_refuses_when_no_role_is_configured() {
        let resource = resource_row("widgets", true);
        let db =
            FakeDb::with_resource_and_record(resource.clone(), record(json!({ "name": "Widget" })))
                .fields(vec![field_row(resource.id, "name")])
                .permissions(vec![read_permission(
                    resource.id,
                    "user",
                    json!(["name"]),
                    None,
                )]);
        let result = service_over(db)
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await;
        let Err(err) = result else {
            panic!("no configured role must be refused")
        };
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn list_records_refuses_when_the_role_has_no_read_permission() {
        let resource = resource_row("widgets", true);
        let db = FakeDb::with_resource_and_record(resource, record(json!({ "name": "Widget" })));
        let result = service_over_with_role(db, "user")
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await;
        let Err(err) = result else {
            panic!("a role with no read permission must be refused")
        };
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test]
    async fn list_records_projects_only_the_permitted_fields() {
        let resource = resource_row("widgets", true);
        let db = FakeDb::with_resource_and_record(
            resource.clone(),
            record(json!({ "name": "Widget", "secret": "shh" })),
        )
        .fields(vec![
            field_row(resource.id, "name"),
            field_row(resource.id, "secret"),
        ])
        .permissions(vec![read_permission(
            resource.id,
            "user",
            json!(["name"]),
            None,
        )]);
        let result = service_over_with_role(db, "user")
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await
            .expect("granted role can list");
        let data = &result.0.records[0].data;
        assert_eq!(data.get("name").and_then(Value::as_str), Some("Widget"));
        assert!(
            data.get("secret").is_none(),
            "field not in the permission's `fields` must not be returned: {data:?}"
        );
    }

    /// Filtering a field the role cannot see must be `invalid_params`, not a
    /// successful empty (or non-empty) page that would oracle the hidden value.
    #[tokio::test]
    async fn list_records_rejects_a_filter_on_a_hidden_field() {
        let resource = resource_row("widgets", true);
        let db = FakeDb::with_resource_and_record(
            resource.clone(),
            record(json!({ "name": "Widget", "secret": "shh" })),
        )
        .fields(vec![
            field_row(resource.id, "name"),
            field_row(resource.id, "secret"),
        ])
        .permissions(vec![read_permission(
            resource.id,
            "user",
            json!(["name"]),
            None,
        )]);
        let result = service_over_with_role(db, "user")
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: vec![FilterParam {
                    field: "secret".to_owned(),
                    op: FilterOp::Eq,
                    value: Some(json!("shh")),
                    kind: None,
                }],
                sort: None,
                limit: None,
                offset: None,
            }))
            .await;
        let Err(err) = result else {
            panic!("filtering a hidden field must be invalid_params, not a 0/N-row oracle")
        };
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert!(
            err.message.contains("secret"),
            "error should name the hidden field: {}",
            err.message
        );
    }

    /// The `list_records` counterpart of
    /// `get_record_fails_closed_on_a_claim_based_row_filter`: a claim-based
    /// filter must exclude the matching row from the page rather than list it.
    #[tokio::test]
    async fn list_records_fails_closed_on_a_claim_based_row_filter() {
        let resource = resource_row("widgets", true);
        let db = FakeDb::with_resource_and_record(
            resource.clone(),
            record(json!({ "name": "Widget", "owner_id": Uuid::new_v4().to_string() })),
        )
        .fields(vec![
            field_row(resource.id, "name"),
            field_row(resource.id, "owner_id"),
        ])
        .permissions(vec![read_permission(
            resource.id,
            "user",
            json!(["name", "owner_id"]),
            Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
        )]);
        let result = service_over_with_role(db, "user")
            .list_records(Parameters(ListRecordsParams {
                table: "widgets".to_owned(),
                filters: Vec::new(),
                sort: None,
                limit: None,
                offset: None,
            }))
            .await
            .expect("resource/role/permission are all valid — only the row is excluded");
        assert_eq!(
            result.0.returned, 0,
            "a claim-based row filter must exclude every row over MCP"
        );
    }

    /// Every tool the router registers, alphabetized.
    const ALL_TOOL_NAMES: [&str; 21] = [
        "attach_field",
        "create_field",
        "create_resource",
        "create_webhook",
        "delete_field",
        "delete_permission",
        "delete_resource",
        "delete_webhook",
        "detach_field",
        "get_record",
        "get_user",
        "get_webhook",
        "grant_permission",
        "list_records",
        "list_resource_fields",
        "list_users",
        "list_webhooks",
        "update_field",
        "update_permission",
        "update_resource",
        "update_resource_field",
    ];

    #[test]
    fn all_tools_are_registered_with_documented_schemas() {
        let tools = DatabaseService::tool_router().list_all();
        let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, ALL_TOOL_NAMES);

        for tool in &tools {
            assert!(
                tool.description.is_some(),
                "{} has no description",
                tool.name
            );
            assert!(
                tool.output_schema.is_some(),
                "{} has no output schema",
                tool.name
            );
        }
    }

    /// The names a caller must pass `confirm: true` to reach. Every one of them
    /// destroys something no other tool can rebuild from what's left.
    const DESTRUCTIVE_TOOL_NAMES: &[&str] = &[
        "delete_field",
        "delete_permission",
        "delete_resource",
        "delete_webhook",
        "detach_field",
    ];

    /// Ties the `destructive_hint` annotation to an actually-enforced `confirm`,
    /// in both directions: a new destructive tool can't ship without the gate,
    /// and a tool carrying the gate can't drop the hint that warns about it.
    #[test]
    fn every_destructive_tool_requires_confirm_in_its_schema() {
        let tools = DatabaseService::tool_router().list_all();

        let mut hinted: Vec<&str> = tools
            .iter()
            .filter(|tool| {
                tool.annotations
                    .as_ref()
                    .and_then(|a| a.destructive_hint)
                    .unwrap_or(false)
            })
            .map(|tool| tool.name.as_ref())
            .collect();
        hinted.sort_unstable();
        assert_eq!(hinted, DESTRUCTIVE_TOOL_NAMES);

        for tool in &tools {
            let required: Vec<&str> = tool
                .input_schema
                .get("required")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let gated = required.contains(&"confirm");
            let destructive = DESTRUCTIVE_TOOL_NAMES.contains(&tool.name.as_ref());
            assert_eq!(
                gated, destructive,
                "{} requires confirm: {gated}, but is destructive: {destructive}",
                tool.name
            );
        }
    }

    /// `confirm: false` must be a refusal, not a slower yes. The resource here
    /// exists and is resolvable, so a missing gate would get as far as
    /// `FakeDb::begin` and fail with a different message.
    #[tokio::test]
    async fn delete_resource_refuses_an_unconfirmed_call() {
        let service = service_over(FakeDb::with_resource(resource_row("widgets", true)));

        let result = service
            .delete_resource(Parameters(DeleteResourceParams {
                resource: "widgets".to_owned(),
                confirm: false,
            }))
            .await;
        let Err(err) = result else {
            panic!("confirm: false must be refused, not deleted");
        };

        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert!(
            err.message.contains("confirm"),
            "the refusal must name the field to set: {}",
            err.message
        );
        assert!(
            err.message.contains("data table"),
            "the refusal must say what would be destroyed: {}",
            err.message
        );
    }

    /// `get_record`/`list_records` keep the `table` convention; schema tools
    /// take `resource`, `field_id`, or `permission_id` instead.
    #[test]
    fn read_tools_take_a_table() {
        let tools = DatabaseService::tool_router().list_all();
        for name in ["get_record", "list_records"] {
            let tool = tools.iter().find(|t| t.name == name).unwrap();
            let properties = tool
                .input_schema
                .get("properties")
                .and_then(Value::as_object);
            assert!(
                properties.is_some_and(|p| p.contains_key("table")),
                "{name} does not take a `table`"
            );
        }
    }

    #[test]
    fn the_catalog_mirrors_the_router() {
        let listed = tools();
        let registered = DatabaseService::tool_router().list_all();

        assert_eq!(listed.len(), registered.len());
        let mut names: Vec<_> = listed.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ALL_TOOL_NAMES);

        // Groups come out in declaration order, names sorted inside one.
        assert!(listed.windows(2).all(|w| w[0].group <= w[1].group));
    }

    #[test]
    fn tools_group_by_plane_not_by_verb() {
        assert_eq!(group_of("create_resource"), ToolGroup::Schema);
        assert_eq!(group_of("update_resource"), ToolGroup::Schema);
        assert_eq!(group_of("delete_resource"), ToolGroup::Schema);
        assert_eq!(group_of("create_field"), ToolGroup::Schema);
        assert_eq!(group_of("update_field"), ToolGroup::Schema);
        assert_eq!(group_of("delete_field"), ToolGroup::Schema);
        assert_eq!(group_of("list_resource_fields"), ToolGroup::Schema);
        assert_eq!(group_of("attach_field"), ToolGroup::Schema);
        assert_eq!(group_of("update_resource_field"), ToolGroup::Schema);
        assert_eq!(group_of("detach_field"), ToolGroup::Schema);
        assert_eq!(group_of("grant_permission"), ToolGroup::Schema);
        assert_eq!(group_of("update_permission"), ToolGroup::Schema);
        assert_eq!(group_of("delete_permission"), ToolGroup::Schema);
        assert_eq!(group_of("create_webhook"), ToolGroup::Schema);
        assert_eq!(group_of("list_users"), ToolGroup::Admin);
        assert_eq!(group_of("create_record"), ToolGroup::Data);
        assert_eq!(group_of("create_api_key"), ToolGroup::Admin);
        assert_eq!(group_of("something_new"), ToolGroup::Data);
        assert_eq!(ToolGroup::Schema.label(), "schema");
    }

    /// `create_role`/`create_relation` were never built, so they fall to `Data`
    /// like any other unknown tool.
    #[test]
    fn there_is_no_create_role_or_create_relation() {
        assert_eq!(group_of("create_role"), ToolGroup::Data);
        assert_eq!(group_of("create_relation"), ToolGroup::Data);
    }

    #[test]
    fn default_protocol_versions_include_2026_07_28() {
        assert!(protocol_versions(false).contains(&ProtocolVersion::V_2026_07_28));
    }

    #[test]
    fn strict_protocol_versions_are_only_2026_07_28() {
        assert_eq!(
            protocol_versions(true).as_ref(),
            [ProtocolVersion::V_2026_07_28]
        );
    }
}
