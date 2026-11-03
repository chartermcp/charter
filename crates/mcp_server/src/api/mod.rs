//! End-user Resource MCP: record CRUD under a real API principal.
//!
//! Distinct from the admin [`super::service::DatabaseService`] surface: no
//! schema/user/webhook tools, and authorization uses the caller's [`Actor`]
//! (API key or access token) rather than `CHARTER_MCP_ROLE`.

use std::borrow::Cow;
use std::sync::Arc;

use axum::Router;
use kernel::db::{Database, Resources};
use kernel::jobs::{NoopQueue, Queue};
use kernel::ledger::{Ledger, NoopLedger};
use kernel::v1::list_query::ListOptions;
use kernel::v1::{
    Action, Actor, AuthorizeError, NoopWebhookDispatch, ResourceService, ServiceError,
    WriteEnvelope, authorize_for_actor, create_record, delete_record, get_record, list_records,
    update_record,
};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Extensions, ProtocolVersion};
use rmcp::transport::stdio;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, Json, ServerHandler, serve_server, tool, tool_handler, tool_router};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::service::dto::{
    GetRecordParams, GetRecordResult, ListRecordsParams, ListRecordsResult, RecordOut,
};
use crate::service::query::{authorize_list_params, build_query};

mod dto;

pub use dto::{
    CreateRecordParams, CreateRecordResult, DeleteRecordParams, DeleteRecordResult,
    UpdateRecordParams, UpdateRecordResult,
};

/// Resource MCP tool router: record CRUD as the authenticated API principal.
#[derive(Clone)]
pub struct ApiService {
    records: ResourceService,
    /// Bound principal: set for stdio (`charter mcp api`), and for HTTP by
    /// [`Self::to_http`]'s session factory (which copies
    /// [`kernel::v1::current_actor`] from the authenticated request task —
    /// the session worker does not inherit Tokio task-locals).
    actor: Option<Actor>,
    strict: bool,
}

#[tool_router]
impl ApiService {
    /// Build a Resource MCP service over `db`. Attach an actor with
    /// [`Self::with_actor`] for stdio; HTTP mounts bind the actor inside
    /// [`Self::to_http`]'s session factory while [`kernel::v1::scope_actor`]
    /// is still active on the request task.
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self::with_deps(
            db,
            Arc::new(NoopLedger),
            Arc::new(NoopQueue),
            Arc::new(NoopWebhookDispatch),
            Arc::new(kernel::v1::NoopLifecycleBroadcast),
        )
    }

    /// Same as [`Self::new`] but with real ledger/queue/webhook/SSE deps (HTTP serve).
    pub fn with_deps(
        db: Arc<dyn Database>,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
        webhooks: Arc<dyn kernel::v1::WebhookDispatch>,
        broadcast: Arc<dyn kernel::v1::LifecycleBroadcast>,
    ) -> Self {
        Self {
            records: ResourceService::new(db, ledger, queue, webhooks, broadcast),
            actor: None,
            strict: false,
        }
    }

    /// Bind a principal for stdio sessions (or tests). HTTP binds via
    /// [`Self::to_http`]'s factory instead.
    #[must_use]
    pub fn with_actor(mut self, actor: Actor) -> Self {
        self.actor = Some(actor);
        self
    }

    /// Narrow to protocol `2026-07-28`, rejecting older clients.
    #[must_use]
    pub const fn strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    /// Resolve the principal used for tool RBAC.
    ///
    /// HTTP: rmcp injects `http::request::Parts` into `extensions`; middleware
    /// stashes the live Bearer [`Actor`] on those Parts. That request actor's
    /// `user_id` must match the session owner (`self.actor`) — otherwise a
    /// stolen `mcp-session-id` plus any valid key could act as the
    /// initializer. On match, tools authorize as the **live** Bearer actor
    /// (current role / row scope), not the initialize-time snapshot.
    ///
    /// Stdio / direct tests: no Parts → use the bound actor or
    /// [`kernel::v1::current_actor`].
    fn acting_principal(&self, extensions: &Extensions) -> Result<Actor, ErrorData> {
        let session = self.actor.clone().or_else(kernel::v1::current_actor);
        let Some(session) = session else {
            return Err(ErrorData::invalid_params(
                "Resource MCP tools require an authenticated API principal \
                 (API key or Bearer access token)",
                None,
            ));
        };

        if let Some(parts) = extensions.get::<axum::http::request::Parts>() {
            let Some(request_actor) = parts.extensions.get::<Actor>() else {
                return Err(ErrorData::invalid_request(
                    "Resource MCP HTTP requests require an authenticated API principal",
                    None,
                ));
            };
            if request_actor.user_id != session.user_id {
                return Err(ErrorData::invalid_request(
                    "Bearer principal does not match this MCP session",
                    None,
                ));
            }
            return Ok(request_actor.clone());
        }

        Ok(session)
    }

    async fn load_and_authorize(
        &self,
        table: &str,
        action: Action,
        actor: &Actor,
    ) -> Result<kernel::v1::ResourceContext, ErrorData> {
        let loaded = Resources::new(Arc::clone(&self.records.db))
            .find(table)
            .await
            .map_err(|err| {
                ErrorData::internal_error(format!("failed to load resource {table:?}: {err}"), None)
            })?
            .ok_or_else(|| {
                ErrorData::invalid_params(format!("resource `{table}` does not exist"), None)
            })?;

        authorize_for_actor(&loaded, actor, action).map_err(|err| match err {
            AuthorizeError::NotFound => {
                ErrorData::invalid_params(format!("resource `{table}` does not exist"), None)
            }
            AuthorizeError::ReadOnly => {
                ErrorData::invalid_params(format!("resource `{table}` is read-only"), None)
            }
            AuthorizeError::NoRole => {
                ErrorData::invalid_params("authenticated identity has no role", None)
            }
            AuthorizeError::NoPermission { role } => ErrorData::invalid_params(
                format!("role `{role}` may not {} `{table}`", action.as_str()),
                None,
            ),
        })
    }

    /// Serve the Resource MCP tool surface over stdio until the client hangs up.
    pub async fn as_stdio(&self) -> std::io::Result<()> {
        let running = serve_server(self.clone(), stdio())
            .await
            .map_err(std::io::Error::other)?;
        running.waiting().await.map_err(std::io::Error::other)?;
        Ok(())
    }

    /// Build the router exposing the Resource MCP surface at `/mcp`.
    ///
    /// Mount under `/v1` (so the public path is `/v1/mcp`) — a static `/mcp`
    /// segment must win over `/v1/{resource}` on the same nest.
    ///
    /// `allowed_hosts` feeds rmcp's DNS-rebinding guard (loopback-only by
    /// default). Pass [`allowed_hosts_for_base_url`] so production `Host`
    /// headers matching `CHARTER_BASE_URL` are accepted without opening the
    /// allowlist to every hostname.
    ///
    /// The session factory snapshots [`kernel::v1::current_actor`] onto each
    /// new `ApiService` while still on the authenticated request task —
    /// `LocalSessionManager` runs tools on a worker that does not inherit
    /// that task-local.
    pub fn to_http(&self, allowed_hosts: impl IntoIterator<Item = impl Into<String>>) -> Router {
        let records = self.records.clone();
        let strict = self.strict;

        let config = if strict {
            StreamableHttpServerConfig::default()
                .with_legacy_session_mode(false)
                .with_stateless_protocol_metadata_required(true)
        } else {
            StreamableHttpServerConfig::default()
        }
        .with_allowed_hosts(allowed_hosts);

        let service = StreamableHttpService::new(
            move || {
                Ok(Self {
                    records: records.clone(),
                    // Capture before spawn_session_worker — task-locals do not
                    // cross into the session worker.
                    actor: kernel::v1::current_actor(),
                    strict,
                })
            },
            Arc::new(LocalSessionManager::default()),
            config,
        );

        Router::new().nest_service("/mcp", service)
    }

    #[tool(
        name = "get_record",
        annotations(title = "Get record", read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_record_tool(
        &self,
        Parameters(params): Parameters<GetRecordParams>,
        extensions: Extensions,
    ) -> Result<Json<GetRecordResult>, ErrorData> {
        let actor = self.acting_principal(&extensions)?;
        let ctx = self
            .load_and_authorize(&params.table, Action::Read, &actor)
            .await?;
        if ctx.allowed_fields.is_empty() {
            return Err(forbidden(&ctx.role, &params.table));
        }

        let opts = ListOptions::page(1, 0);

        match get_record(&self.records, &ctx, Some(&actor), &opts, params.id).await {
            Ok(show) => Ok(Json(GetRecordResult {
                table: params.table,
                found: true,
                record: Some(record_out_from_resource_object(&show.data)?),
            })),
            Err(ServiceError::NotFound) => Ok(Json(GetRecordResult {
                table: params.table,
                found: false,
                record: None,
            })),
            Err(err) => Err(service_error(err)),
        }
    }

    #[tool(
        name = "list_records",
        annotations(title = "List records", read_only_hint = true, idempotent_hint = true)
    )]
    async fn list_records_tool(
        &self,
        Parameters(params): Parameters<ListRecordsParams>,
        extensions: Extensions,
    ) -> Result<Json<ListRecordsResult>, ErrorData> {
        let ListRecordsParams {
            table,
            filters,
            sort,
            limit,
            offset,
        } = params;

        let actor = self.acting_principal(&extensions)?;
        let ctx = self
            .load_and_authorize(&table, Action::Read, &actor)
            .await?;
        if ctx.allowed_fields.is_empty() {
            return Err(forbidden(&ctx.role, &table));
        }

        authorize_list_params(&filters, sort.as_ref(), &ctx.allowed_fields, &table)
            .map_err(|detail| ErrorData::invalid_params(detail, None))?;

        let query = build_query(filters, sort, limit, offset)
            .map_err(|detail| ErrorData::invalid_params(detail, None))?;

        let mut opts = ListOptions::page(query.limit, query.offset);
        opts.filters = query.filters;
        opts.sort = query.sort;

        let page = list_records(&self.records, &ctx, Some(&actor), &opts)
            .await
            .map_err(service_error)?;

        let records = page
            .data
            .iter()
            .map(record_out_from_resource_object)
            .collect::<Result<Vec<_>, _>>()?;

        let returned = records.len();
        let has_more = i64::try_from(returned).unwrap_or(i64::MAX) >= opts.limit;

        Ok(Json(ListRecordsResult {
            table,
            returned,
            limit: opts.limit,
            offset: opts.offset,
            has_more,
            records,
        }))
    }

    #[tool(
        name = "create_record",
        annotations(
            title = "Create record",
            read_only_hint = false,
            destructive_hint = false
        )
    )]
    async fn create_record_tool(
        &self,
        Parameters(params): Parameters<CreateRecordParams>,
        extensions: Extensions,
    ) -> Result<Json<CreateRecordResult>, ErrorData> {
        let actor = self.acting_principal(&extensions)?;
        let ctx = self
            .load_and_authorize(&params.table, Action::Create, &actor)
            .await?;
        if ctx.allowed_fields.is_empty() {
            return Err(forbidden(&ctx.role, &params.table));
        }

        let envelope = WriteEnvelope {
            type_name: Some(params.table.clone()),
            attributes: params.attributes,
            envelope_extras: Map::new(),
        };

        let created = create_record(&self.records, &ctx, Some(&actor), envelope)
            .await
            .map_err(service_error)?;

        Ok(Json(CreateRecordResult {
            table: params.table,
            record: record_out_from_resource_object(&created.data)?,
        }))
    }

    #[tool(
        name = "update_record",
        annotations(
            title = "Update record",
            read_only_hint = false,
            destructive_hint = false
        )
    )]
    async fn update_record_tool(
        &self,
        Parameters(params): Parameters<UpdateRecordParams>,
        extensions: Extensions,
    ) -> Result<Json<UpdateRecordResult>, ErrorData> {
        let actor = self.acting_principal(&extensions)?;
        let ctx = self
            .load_and_authorize(&params.table, Action::Update, &actor)
            .await?;
        if ctx.allowed_fields.is_empty() {
            return Err(forbidden(&ctx.role, &params.table));
        }

        let envelope = WriteEnvelope {
            type_name: Some(params.table.clone()),
            attributes: params.attributes,
            envelope_extras: Map::new(),
        };

        let updated = update_record(&self.records, &ctx, Some(&actor), params.id, envelope)
            .await
            .map_err(service_error)?;

        Ok(Json(UpdateRecordResult {
            table: params.table,
            record: record_out_from_resource_object(&updated.data)?,
        }))
    }

    #[tool(
        name = "delete_record",
        annotations(
            title = "Delete record",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true
        )
    )]
    async fn delete_record_tool(
        &self,
        Parameters(params): Parameters<DeleteRecordParams>,
        extensions: Extensions,
    ) -> Result<Json<DeleteRecordResult>, ErrorData> {
        let actor = self.acting_principal(&extensions)?;
        let ctx = self
            .load_and_authorize(&params.table, Action::Delete, &actor)
            .await?;

        match delete_record(&self.records, &ctx, Some(&actor), params.id).await {
            Ok(()) => Ok(Json(DeleteRecordResult {
                table: params.table,
                id: params.id,
                deleted: true,
            })),
            Err(ServiceError::NotFound) => Ok(Json(DeleteRecordResult {
                table: params.table,
                id: params.id,
                deleted: false,
            })),
            Err(err) => Err(service_error(err)),
        }
    }
}

#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(
    name = "charter-api",
    instructions = "Access records on a Charter-built API as the authenticated user. \
                    Use get_record/list_records/create_record/update_record/delete_record. \
                    Calls are checked against that user's role and permissions — the same \
                    rules as REST /v1."
)]
impl ServerHandler for ApiService {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        if self.strict {
            Cow::Borrowed(&[ProtocolVersion::V_2026_07_28])
        } else {
            Cow::Borrowed(ProtocolVersion::KNOWN_VERSIONS)
        }
    }
}

/// Hostnames accepted by Resource MCP HTTP: loopback plus the host from the
/// deployment public URL (`AuthConfig.base_url` / `CHARTER_BASE_URL`).
///
/// Bare hostnames match any port (rmcp's allowlist rule). This keeps DNS
/// rebinding protection for unexpected hosts while allowing documented
/// clients that POST to `https://your-host/v1/mcp`.
#[must_use]
pub fn allowed_hosts_for_base_url(base_url: &str) -> Vec<String> {
    let mut hosts = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ];
    if let Ok(uri) = base_url.parse::<axum::http::Uri>()
        && let Some(authority) = uri.authority()
    {
        let host = authority.host();
        if !hosts.iter().any(|h| h == host) {
            hosts.push(host.to_owned());
        }
    }
    hosts
}

/// Every Resource MCP tool name, for banners and docs listings.
#[must_use]
pub fn tools() -> Vec<crate::ToolInfo> {
    ApiService::tool_router()
        .list_all()
        .into_iter()
        .map(|tool| crate::ToolInfo {
            group: crate::ToolGroup::Data,
            name: tool.name.into_owned(),
        })
        .collect()
}

fn forbidden(role: &str, table: &str) -> ErrorData {
    ErrorData::invalid_params(
        format!("role `{role}` may not read `{table}` (no permitted fields)"),
        None,
    )
}

fn service_error(err: ServiceError) -> ErrorData {
    match err {
        ServiceError::NotFound => ErrorData::invalid_params("record not found", None),
        ServiceError::BadParams(errors) => {
            let detail = errors
                .into_iter()
                .map(|e| e.detail)
                .collect::<Vec<_>>()
                .join("; ");
            ErrorData::invalid_params(detail, None)
        }
        ServiceError::Validation(errors) => {
            let details: Vec<Value> = errors
                .errors
                .into_iter()
                .map(|e| {
                    serde_json::json!({ "field": e.field, "code": e.code, "message": e.message })
                })
                .collect();
            ErrorData::invalid_params(
                "record validation failed",
                Some(serde_json::json!({ "errors": details })),
            )
        }
        ServiceError::TypeMismatch { resource } => {
            ErrorData::invalid_params(format!("`data.type` must be `{resource}`"), None)
        }
        ServiceError::RowValidation(_)
        | ServiceError::EmptyCsv
        | ServiceError::TooManyRows
        | ServiceError::Db(_)
        | ServiceError::Internal { .. } => ErrorData::internal_error(err.to_string(), None),
    }
}

fn record_out_from_resource_object(data: &Value) -> Result<RecordOut, ErrorData> {
    let obj = data
        .as_object()
        .ok_or_else(|| ErrorData::internal_error("expected a JSON:API resource object", None))?;
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| ErrorData::internal_error("resource object missing id", None))?;
    let mut attrs = obj
        .get("attributes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let created_at = attrs
        .remove("created_at")
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| ErrorData::internal_error("resource object missing created_at", None))?;
    let updated_at = attrs
        .remove("updated_at")
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| ErrorData::internal_error("resource object missing updated_at", None))?;
    Ok(RecordOut {
        id,
        created_at,
        updated_at,
        data: Value::Object(attrs),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use kernel::db::{
        Database, DatabaseError, DatabaseResult, DbFilter, DbListQuery, PermissionRow, Record,
        ResourceField, ResourceRow, Transaction,
    };
    use rmcp::handler::server::wrapper::Parameters;
    use serde_json::json;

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

        fn fields(mut self, fields: Vec<ResourceField>) -> Self {
            self.fields = fields;
            self
        }

        fn permissions(mut self, permissions: Vec<PermissionRow>) -> Self {
            self.permissions = permissions;
            self
        }

        fn records(mut self, records: Vec<Record>) -> Self {
            self.records = records;
            self
        }
    }

    fn resource_row(name: &str) -> ResourceRow {
        let now = Utc::now();
        ResourceRow {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            created_at: now,
            updated_at: now,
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

    fn permission(resource_id: Uuid, role: &str, action: &str, fields: Value) -> PermissionRow {
        let now = Utc::now();
        PermissionRow {
            id: Uuid::new_v4(),
            resource_id,
            role: role.to_owned(),
            action: action.to_owned(),
            fields,
            filters: None,
            checks: None,
            created_at: now,
            updated_at: now,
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

        async fn insert(&self, _table: &str, data: &Value) -> DatabaseResult<Record> {
            let now = Utc::now();
            Ok(Record {
                id: Uuid::new_v4(),
                created_at: now,
                updated_at: now,
                deleted_at: None,
                data: data.clone(),
            })
        }

        async fn get(
            &self,
            _table: &str,
            id: Uuid,
            _scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            Ok(self.records.iter().find(|r| r.id == id).cloned())
        }

        async fn list(&self, _table: &str, _query: &DbListQuery) -> DatabaseResult<Vec<Record>> {
            Ok(self.records.clone())
        }

        async fn list_by_ids(
            &self,
            _table: &str,
            ids: &[Uuid],
            _scope: &[DbFilter],
        ) -> DatabaseResult<Vec<Record>> {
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
            id: Uuid,
            data: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            Ok(self.records.iter().find(|r| r.id == id).map(|r| Record {
                id: r.id,
                created_at: r.created_at,
                updated_at: Utc::now(),
                deleted_at: None,
                data: data.clone(),
            }))
        }

        async fn delete(
            &self,
            _table: &str,
            id: Uuid,
            _scope: &[DbFilter],
        ) -> DatabaseResult<bool> {
            Ok(self.records.iter().any(|r| r.id == id))
        }

        async fn scope_admits(
            &self,
            _candidate: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<bool> {
            Ok(true)
        }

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
                    .map(|f| serde_json::to_value(f).expect("serialize"))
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
                    .map(|p| serde_json::to_value(p).expect("serialize"))
                    .collect());
            }
            if sql.contains("FROM metadata_resources r WHERE r.name") {
                let name = params.first().and_then(Value::as_str).unwrap_or_default();
                return Ok(self
                    .resources
                    .iter()
                    .find(|r| r.name == name)
                    .map(|r| vec![serde_json::to_value(r).expect("serialize")])
                    .unwrap_or_default());
            }
            if sql.contains("FROM metadata_resources r WHERE r.id") {
                let id = params
                    .first()
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok());
                return Ok(id
                    .and_then(|id| self.resources.iter().find(|r| r.id == id))
                    .map(|r| vec![serde_json::to_value(r).expect("serialize")])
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

    fn user_actor() -> Actor {
        Actor {
            user_id: Uuid::new_v4(),
            role: Some("user".to_owned()),
            label: "test user".to_owned(),
        }
    }

    fn service_with(db: FakeDb, actor: Actor) -> ApiService {
        ApiService::new(Arc::new(db)).with_actor(actor)
    }

    #[tokio::test]
    async fn refuses_without_an_actor() {
        let resource = resource_row("widgets");
        let db =
            FakeDb::with_resource(resource.clone()).fields(vec![field_row(resource.id, "title")]);
        let Err(err) = ApiService::new(Arc::new(db))
            .get_record_tool(
                Parameters(GetRecordParams {
                    table: "widgets".to_owned(),
                    id: Uuid::new_v4(),
                }),
                Extensions::new(),
            )
            .await
        else {
            panic!("must refuse without an actor");
        };
        assert!(
            err.message.contains("authenticated API principal"),
            "{}",
            err.message
        );
    }

    #[tokio::test]
    async fn get_record_reads_when_role_permits() {
        let resource = resource_row("widgets");
        let id = Uuid::new_v4();
        let now = Utc::now();
        let db = FakeDb::with_resource(resource.clone())
            .fields(vec![field_row(resource.id, "title")])
            .permissions(vec![permission(
                resource.id,
                "user",
                "read",
                json!(["title"]),
            )])
            .records(vec![Record {
                id,
                created_at: now,
                updated_at: now,
                deleted_at: None,
                data: json!({ "title": "hello" }),
            }]);

        let result = service_with(db, user_actor())
            .get_record_tool(
                Parameters(GetRecordParams {
                    table: "widgets".to_owned(),
                    id,
                }),
                Extensions::new(),
            )
            .await
            .expect("get succeeds")
            .0;

        assert!(result.found);
        assert_eq!(result.record.unwrap().data["title"], json!("hello"));
    }

    #[tokio::test]
    async fn get_record_refuses_when_role_lacks_permission() {
        let resource = resource_row("widgets");
        let db = FakeDb::with_resource(resource.clone())
            .fields(vec![field_row(resource.id, "title")])
            .permissions(vec![permission(
                resource.id,
                "admin",
                "read",
                json!(["title"]),
            )]);

        let Err(err) = service_with(db, user_actor())
            .get_record_tool(
                Parameters(GetRecordParams {
                    table: "widgets".to_owned(),
                    id: Uuid::new_v4(),
                }),
                Extensions::new(),
            )
            .await
        else {
            panic!("must refuse without permission");
        };
        assert!(err.message.contains("may not"), "{}", err.message);
    }

    #[tokio::test]
    async fn create_record_writes_when_role_permits() {
        let resource = resource_row("widgets");
        let db = FakeDb::with_resource(resource.clone())
            .fields(vec![field_row(resource.id, "title")])
            .permissions(vec![permission(
                resource.id,
                "user",
                "create",
                json!(["title"]),
            )]);

        let result = service_with(db, user_actor())
            .create_record_tool(
                Parameters(CreateRecordParams {
                    table: "widgets".to_owned(),
                    attributes: json!({ "title": "new" }).as_object().cloned().unwrap(),
                }),
                Extensions::new(),
            )
            .await
            .expect("create succeeds")
            .0;

        assert_eq!(result.record.data["title"], json!("new"));
    }

    #[test]
    fn tools_lists_the_crud_surface() {
        let names: Vec<_> = tools().into_iter().map(|t| t.name).collect();
        for expected in [
            "get_record",
            "list_records",
            "create_record",
            "update_record",
            "delete_record",
        ] {
            assert!(names.contains(&expected.to_owned()), "{names:?}");
        }
        assert_eq!(names.len(), 5);
    }

    #[test]
    fn allowed_hosts_includes_loopback_and_base_url_host() {
        let hosts = allowed_hosts_for_base_url("https://api.example.com");
        assert!(hosts.contains(&"localhost".to_owned()));
        assert!(hosts.contains(&"127.0.0.1".to_owned()));
        assert!(hosts.contains(&"::1".to_owned()));
        assert!(hosts.contains(&"api.example.com".to_owned()));
        assert!(!hosts.iter().any(|h| h.contains("evil")));
    }

    #[test]
    fn allowed_hosts_dedupes_when_base_url_is_loopback() {
        let hosts = allowed_hosts_for_base_url("http://localhost:3000");
        assert_eq!(
            hosts.iter().filter(|h| h.as_str() == "localhost").count(),
            1
        );
    }

    async fn post_mcp(
        app: &Router,
        host: &str,
        session_id: Option<&str>,
        body: Value,
    ) -> (axum::http::StatusCode, String, Option<String>) {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let mut builder = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("Host", host)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(session_id) = session_id {
            builder = builder
                .header("mcp-session-id", session_id)
                .header("Mcp-Protocol-Version", "2025-06-18");
        }
        let request = builder
            .body(Body::from(serde_json::to_vec(&body).expect("json")))
            .expect("build request");
        let response = ServiceExt::oneshot(app.clone(), request)
            .await
            .expect("oneshot");
        let status = response.status();
        let next_session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (
            status,
            String::from_utf8_lossy(&bytes).into_owned(),
            next_session,
        )
    }

    fn initialize_body() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0.0.0" }
            }
        })
    }

    #[tokio::test]
    async fn http_accepts_deployment_host_from_base_url() {
        let resource = resource_row("widgets");
        let db = FakeDb::with_resource(resource);
        let app = ApiService::new(Arc::new(db))
            .to_http(allowed_hosts_for_base_url("https://api.example.com"));

        let (status, body, _) = post_mcp(&app, "api.example.com", None, initialize_body()).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        assert!(!body.contains("Host header is not allowed"), "{body}");
    }

    #[tokio::test]
    async fn http_rejects_unexpected_host() {
        let resource = resource_row("widgets");
        let db = FakeDb::with_resource(resource);
        let app = ApiService::new(Arc::new(db))
            .to_http(allowed_hosts_for_base_url("https://api.example.com"));

        let (status, body, _) = post_mcp(&app, "evil.example.net", None, initialize_body()).await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("Host header is not allowed"), "{body}");
    }

    #[tokio::test]
    async fn http_tool_call_succeeds_with_actor_bound_from_request_task() {
        use axum::extract::Request;
        use axum::middleware::{Next, from_fn};
        use axum::response::Response;

        let resource = resource_row("widgets");
        let id = Uuid::new_v4();
        let now = Utc::now();
        let db = FakeDb::with_resource(resource.clone())
            .fields(vec![field_row(resource.id, "title")])
            .permissions(vec![permission(
                resource.id,
                "user",
                "read",
                json!(["title"]),
            )])
            .records(vec![Record {
                id,
                created_at: now,
                updated_at: now,
                deleted_at: None,
                data: json!({ "title": "hello" }),
            }]);

        let actor = user_actor();
        let actor_for_mw = actor.clone();
        let app = ApiService::new(Arc::new(db))
            .to_http(allowed_hosts_for_base_url("http://localhost:3000"))
            .layer(from_fn(move |mut req: Request, next: Next| {
                let actor = actor_for_mw.clone();
                async move {
                    req.extensions_mut().insert(actor.clone());
                    let response: Response = kernel::v1::scope_actor(actor, next.run(req)).await;
                    response
                }
            }));

        let (status, body, session) = post_mcp(&app, "localhost", None, initialize_body()).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        let session = session.expect("mcp-session-id");

        let (status, _, _) = post_mcp(
            &app,
            "localhost",
            Some(&session),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::ACCEPTED);

        let (status, body, _) = post_mcp(
            &app,
            "localhost",
            Some(&session),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "get_record",
                    "arguments": { "table": "widgets", "id": id }
                }
            }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        assert!(
            !body.contains("authenticated API principal"),
            "tool must see the session-bound actor, got: {body}"
        );
        assert!(!body.contains("does not match this MCP session"), "{body}");
        assert!(
            body.contains("hello") || body.contains("\"found\""),
            "{body}"
        );
    }

    #[tokio::test]
    async fn http_tool_call_rejects_bearer_that_does_not_own_session() {
        use axum::extract::Request;
        use axum::middleware::{Next, from_fn};
        use axum::response::Response;

        let resource = resource_row("widgets");
        let id = Uuid::new_v4();
        let now = Utc::now();
        let db = FakeDb::with_resource(resource.clone())
            .fields(vec![field_row(resource.id, "title")])
            .permissions(vec![permission(
                resource.id,
                "user",
                "read",
                json!(["title"]),
            )])
            .records(vec![Record {
                id,
                created_at: now,
                updated_at: now,
                deleted_at: None,
                data: json!({ "title": "hello" }),
            }]);

        let owner = user_actor();
        let other = user_actor();
        assert_ne!(owner.user_id, other.user_id);

        // Swap the attached Bearer principal after initialize so tools/call
        // carries a different user than the session owner.
        let principal = Arc::new(std::sync::Mutex::new(owner.clone()));
        let principal_for_mw = Arc::clone(&principal);
        let app = ApiService::new(Arc::new(db))
            .to_http(allowed_hosts_for_base_url("http://localhost:3000"))
            .layer(from_fn(move |mut req: Request, next: Next| {
                let principal = Arc::clone(&principal_for_mw);
                async move {
                    let actor = principal.lock().expect("lock").clone();
                    req.extensions_mut().insert(actor.clone());
                    let response: Response = kernel::v1::scope_actor(actor, next.run(req)).await;
                    response
                }
            }));

        let (status, body, session) = post_mcp(&app, "localhost", None, initialize_body()).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        let session = session.expect("mcp-session-id");

        let (status, _, _) = post_mcp(
            &app,
            "localhost",
            Some(&session),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::ACCEPTED);

        *principal.lock().expect("lock") = other;

        let (status, body, _) = post_mcp(
            &app,
            "localhost",
            Some(&session),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "get_record",
                    "arguments": { "table": "widgets", "id": id }
                }
            }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
        assert!(
            body.contains("does not match this MCP session"),
            "must reject mismatched Bearer, got: {body}"
        );
        assert!(!body.contains("hello"), "{body}");
    }

    #[test]
    fn acting_principal_rejects_http_parts_with_mismatched_actor() {
        let owner = user_actor();
        let other = user_actor();
        let service = ApiService::new(Arc::new(FakeDb::default())).with_actor(owner);

        let (mut parts, ()) = axum::http::Request::new(()).into_parts();
        parts.extensions.insert(other);
        let mut extensions = Extensions::new();
        extensions.insert(parts);

        let Err(err) = service.acting_principal(&extensions) else {
            panic!("must reject mismatched request actor");
        };
        assert!(
            err.message.contains("does not match this MCP session"),
            "{}",
            err.message
        );
    }

    #[test]
    fn acting_principal_accepts_http_parts_with_matching_actor() {
        let owner = user_actor();
        let service = ApiService::new(Arc::new(FakeDb::default())).with_actor(owner.clone());

        let (mut parts, ()) = axum::http::Request::new(()).into_parts();
        parts.extensions.insert(owner.clone());
        let mut extensions = Extensions::new();
        extensions.insert(parts);

        let actor = service
            .acting_principal(&extensions)
            .expect("matching Bearer must pass");
        assert_eq!(actor.user_id, owner.user_id);
    }

    #[test]
    fn acting_principal_prefers_live_bearer_role_over_session_snapshot() {
        // Session opened while the user was `admin`; later Bearer still same
        // user_id but role demoted to `user` — RBAC must use the live role.
        let session_owner = Actor {
            user_id: Uuid::new_v4(),
            role: Some("admin".to_owned()),
            label: "elevated at init".to_owned(),
        };
        let live = Actor {
            user_id: session_owner.user_id,
            role: Some("user".to_owned()),
            label: "demoted on this request".to_owned(),
        };
        let service = ApiService::new(Arc::new(FakeDb::default())).with_actor(session_owner);

        let (mut parts, ()) = axum::http::Request::new(()).into_parts();
        parts.extensions.insert(live.clone());
        let mut extensions = Extensions::new();
        extensions.insert(parts);

        let actor = service
            .acting_principal(&extensions)
            .expect("same user_id must pass");
        assert_eq!(actor.user_id, live.user_id);
        assert_eq!(actor.role.as_deref(), Some("user"));
        assert_eq!(actor.label, "demoted on this request");
    }
}
