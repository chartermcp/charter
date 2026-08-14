//! The MCP tool surface over the [`db::Database`] port and the [`registry`]
//! validate-then-persist layer: `get_record`/`list_records` wrap the port,
//! the schema-mutation tools wrap `registry::{Resources, Fields, Permissions}`.
//!
//! Filter, sort, and paging semantics must stay in sync with the HTTP query
//! grammar in `crates/server/src/http/list_query.rs`.

use std::borrow::Cow;
use std::sync::Arc;

use axum::Router;
use db::Database;
use registry::{Fields, Permissions, RegistryError, Resources};
use rmcp::{
    ErrorData, Json, ServerHandler,
    handler::server::wrapper::Parameters,
    model::ProtocolVersion,
    serve_server, tool, tool_handler, tool_router,
    transport::{
        stdio,
        streamable_http_server::{
            StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
        },
    },
};
use uuid::Uuid;

mod dto;
mod errors;
mod query;

pub use dto::{
    CreateFieldParams, CreateResourceParams, DeleteFieldParams, DeletePermissionParams,
    DeleteResourceParams, DeleteResult, FieldOut, FilterOp, FilterParam, GetRecordParams,
    GetRecordResult, GrantPermissionParams, ListRecordsParams, ListRecordsResult, PermissionOut,
    RecordOut, RelationParam, ResourceOut, SortDirection, SortParam, UpdateFieldParams,
    UpdateFieldResult, UpdatePermissionParams, UpdatePermissionResult, UpdateResourceParams,
    UpdateResourceResult, ValueKind,
};
use errors::{db_error, registry_error};
use query::build_query;

/// Run after a tool changes resources, fields, or permissions.
type SchemaHook = Arc<dyn Fn() + Send + Sync>;

/// The MCP tool router, bound to a [`Database`] shared by every tool call.
#[derive(Clone)]
pub struct DatabaseService {
    db: Arc<dyn Database>,
    on_schema_change: Option<SchemaHook>,
    strict: bool,
}

#[tool_router]
impl DatabaseService {
    /// Build a service over `db`, serving every protocol revision the SDK knows.
    ///
    /// Callers that honour `CHARTER_MCP_STRICT` pass [`crate::strict_from_env`]
    /// to [`Self::strict`].
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self {
            db,
            on_schema_change: None,
            strict: false,
        }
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

    fn schema_changed(&self) {
        if let Some(hook) = &self.on_schema_change {
            hook();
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
        let on_schema_change = self.on_schema_change.clone();
        let strict = self.strict;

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
                    on_schema_change: on_schema_change.clone(),
                    strict,
                })
            },
            Arc::new(LocalSessionManager::default()),
            config,
        );

        Router::new().nest_service("/mcp", service)
    }

    /// Fetch a single record from a resource by its UUID.
    ///
    /// Soft-deleted records are treated as missing (`found: false`, not an error).
    #[tool(
        name = "get_record",
        annotations(title = "Get record", read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_record(
        &self,
        Parameters(params): Parameters<GetRecordParams>,
    ) -> Result<Json<GetRecordResult>, ErrorData> {
        let record = self
            .db
            .get(&params.table, params.id)
            .await
            .map_err(|err| db_error(&params.table, &err))?;

        Ok(Json(GetRecordResult {
            table: params.table,
            found: record.is_some(),
            record: record.map(RecordOut::from),
        }))
    }

    /// List records from a resource, with optional filtering, sorting, and paging.
    ///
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

        let query = build_query(filters, sort, limit, offset)
            .map_err(|detail| ErrorData::invalid_params(detail, None))?;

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
            records: records.into_iter().map(RecordOut::from).collect(),
        }))
    }

    /// Create a new resource (an API-exposed table).
    ///
    /// Starts with no fields and no permissions — follow up with `create_field`
    /// and `grant_permission` to shape it.
    #[tool(name = "create_resource", annotations(title = "Create resource"))]
    async fn create_resource(
        &self,
        Parameters(params): Parameters<CreateResourceParams>,
    ) -> Result<Json<ResourceOut>, ErrorData> {
        let row = Resources::new(Arc::clone(&self.db))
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
        let row = Resources::new(Arc::clone(&self.db))
            .update(id, params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdateResourceResult {
            found: row.is_some(),
            resource: row.map(ResourceOut::from),
        }))
    }

    /// Delete a resource, along with its fields and permissions.
    ///
    /// Does not touch the resource's records — only removes it from the schema,
    /// so the underlying table stops being exposed through the API.
    #[tool(
        name = "delete_resource",
        annotations(title = "Delete resource", destructive_hint = true)
    )]
    async fn delete_resource(
        &self,
        Parameters(params): Parameters<DeleteResourceParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        let id = resolve_resource_id(&self.db, &params.resource).await?;
        let deleted = Resources::new(Arc::clone(&self.db))
            .delete(id)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }

    /// Add a field to a resource.
    ///
    /// `enum` fields need a non-empty `enum_values`; `relation` fields need
    /// `relations`; every other type ignores both.
    #[tool(name = "create_field", annotations(title = "Create field"))]
    async fn create_field(
        &self,
        Parameters(params): Parameters<CreateFieldParams>,
    ) -> Result<Json<FieldOut>, ErrorData> {
        let resource_id = resolve_resource_id(&self.db, &params.resource).await?;
        let row = Fields::new(Arc::clone(&self.db))
            .create(params.into_input(resource_id))
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(FieldOut::from(row)))
    }

    /// Update a field's definition.
    ///
    /// Only the properties present in the call are changed. Validation runs
    /// against the field's *effective* type — its current type unless this
    /// call also changes `type`.
    #[tool(
        name = "update_field",
        annotations(title = "Update field", idempotent_hint = true)
    )]
    async fn update_field(
        &self,
        Parameters(params): Parameters<UpdateFieldParams>,
    ) -> Result<Json<UpdateFieldResult>, ErrorData> {
        let field_id = params.field_id;
        let row = Fields::new(Arc::clone(&self.db))
            .update(field_id, params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdateFieldResult {
            found: row.is_some(),
            field: row.map(FieldOut::from),
        }))
    }

    /// Remove a field from a resource.
    ///
    /// Existing records keep whatever data is already stored under this key —
    /// this only stops it being part of the resource's schema going forward.
    #[tool(
        name = "delete_field",
        annotations(title = "Delete field", destructive_hint = true)
    )]
    async fn delete_field(
        &self,
        Parameters(params): Parameters<DeleteFieldParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        let deleted = Fields::new(Arc::clone(&self.db))
            .delete(params.field_id)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }

    /// Grant a role permission to perform an action on a resource.
    ///
    /// `role` is free text — there is no roles table, so this is the create
    /// verb for permissions rather than `create_permission`.
    #[tool(name = "grant_permission", annotations(title = "Grant permission"))]
    async fn grant_permission(
        &self,
        Parameters(params): Parameters<GrantPermissionParams>,
    ) -> Result<Json<PermissionOut>, ErrorData> {
        let resource_id = resolve_resource_id(&self.db, &params.resource).await?;
        let row = Permissions::new(Arc::clone(&self.db))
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
        let row = Permissions::new(Arc::clone(&self.db))
            .update(permission_id, params.into())
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(UpdatePermissionResult {
            found: row.is_some(),
            permission: row.map(PermissionOut::from),
        }))
    }

    /// Revoke a permission grant.
    #[tool(
        name = "delete_permission",
        annotations(title = "Delete permission", destructive_hint = true)
    )]
    async fn delete_permission(
        &self,
        Parameters(params): Parameters<DeletePermissionParams>,
    ) -> Result<Json<DeleteResult>, ErrorData> {
        let deleted = Permissions::new(Arc::clone(&self.db))
            .delete(params.permission_id)
            .await
            .map_err(registry_error)?;
        self.schema_changed();
        Ok(Json(DeleteResult { deleted }))
    }
}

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
        "create_resource" | "update_resource" | "delete_resource" | "create_field"
        | "update_field" | "delete_field" | "grant_permission" | "update_permission"
        | "delete_permission" => ToolGroup::Schema,
        "create_api_key" | "export_definition" => ToolGroup::Admin,
        _ => ToolGroup::Data,
    }
}

/// Resolve a resource name-or-UUID into its id via [`db::Resources::find`],
/// which accepts either form.
async fn resolve_resource_id(db: &Arc<dyn Database>, id_or_name: &str) -> Result<Uuid, ErrorData> {
    let found = db::Resources::new(Arc::clone(db))
        .find(id_or_name)
        .await
        .map_err(|err| registry_error(RegistryError::from(err)))?;

    found
        .map(|found| found.resource.id)
        .ok_or_else(|| ErrorData::invalid_params(format!("no such resource: {id_or_name:?}"), None))
}

#[cfg(test)]
mod tests {
    use rmcp::model::ProtocolVersion;
    use serde_json::Value;

    use super::{DatabaseService, ToolGroup, group_of, protocol_versions, tools};

    /// Every tool the router registers, alphabetized.
    const ALL_TOOL_NAMES: [&str; 11] = [
        "create_field",
        "create_resource",
        "delete_field",
        "delete_permission",
        "delete_resource",
        "get_record",
        "grant_permission",
        "list_records",
        "update_field",
        "update_permission",
        "update_resource",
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
        assert_eq!(group_of("grant_permission"), ToolGroup::Schema);
        assert_eq!(group_of("update_permission"), ToolGroup::Schema);
        assert_eq!(group_of("delete_permission"), ToolGroup::Schema);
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
