//! The MCP tool surface over the [`db::Database`] port and the [`registry`]
//! validate-then-persist layer.
//!
//! `get_record`/`list_records` are thin, read-only translations of one
//! [`db::Database`] method into a schema-described request/response pair.
//! The nine schema-mutation tools (`create_resource` through
//! `delete_permission`) are thin wrappers over `registry::{Resources, Fields,
//! Permissions}` instead: validation and jsonb shaping live there, shared
//! with the HTTP metadata API, so this crate's job is only to translate
//! between MCP's wire shapes and the registry's `types::*Input` DTOs. In both
//! cases the parameter types carry the documentation an MCP client shows the
//! model, so they are deliberately more explicit than the layer they wrap.
//!
//! Filter, sort, and paging semantics are ported from the HTTP query grammar in
//! `crates/api/src/http/list_query.rs` — the two planes must agree, so treat that
//! file as the source of truth when changing anything here.

use std::sync::Arc;

use axum::Router;
use chrono::{DateTime, Utc};
use db::{
    Database, DatabaseError, DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort,
    FieldKind, Record,
};
use registry::{Fields, Permissions, RegistryError, Resources};
use rmcp::{
    ErrorData, Json, ServerHandler,
    handler::server::wrapper::Parameters,
    serve_server, tool, tool_handler, tool_router,
    transport::{
        stdio,
        streamable_http_server::{
            StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
        },
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// Rows returned when the caller doesn't ask for a `limit`.
const DEFAULT_LIMIT: i64 = 100;
/// Ceiling on `limit`. Larger requests clamp rather than fail.
const MAX_LIMIT: i64 = 1000;

#[derive(Clone)]
pub struct DatabaseService {
    db: Arc<dyn Database>,
}

#[tool_router]
impl DatabaseService {
    pub fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Serve the tool surface over stdio until the client hangs up.
    ///
    /// This is the transport a client speaks when it launches `charter mcp` as a
    /// child process. The caller owns the runtime — nothing in this crate builds
    /// one, so the CLI's current-thread runtime is enough.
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
    /// Streamable HTTP is the transport MCP clients (Claude Code, the MCP
    /// Inspector) speak over plain HTTP. A fresh [`DatabaseService`] is built per
    /// session; they all share the one connection pool.
    pub fn to_http(&self) -> Router {
        let db = Arc::clone(&self.db);

        // The default config only accepts `Host: localhost | 127.0.0.1 | ::1`,
        // which is rmcp's guard against DNS rebinding attacks on locally-bound
        // servers. Anything reachable under a real hostname has to widen that
        // with `.with_allowed_hosts([..])` — bind address alone is not enough.
        let service = StreamableHttpService::new(
            move || Ok(Self::new(Arc::clone(&db))),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );

        Router::new().nest_service("/mcp", service)
    }

    /// Fetch a single record from a resource by its UUID.
    ///
    /// Soft-deleted records are treated as missing: the call succeeds with
    /// `found: false` rather than reporting an error.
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
    /// Soft-deleted records are never returned. Results come back newest-first
    /// unless `sort` says otherwise. Filters are combined with AND and apply to
    /// keys inside each record's `data` object.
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
            // The port reports no total, so a full page is the cheapest honest
            // signal that another page may exist.
            has_more: i64::try_from(returned).is_ok_and(|n| n >= query.limit),
            records: records.into_iter().map(RecordOut::from).collect(),
        }))
    }

    /// Create a new resource (an API-exposed table).
    ///
    /// The resource starts with no fields and no permissions — follow up with
    /// `create_field` and `grant_permission` to shape it. `enabled`,
    /// `read_only`, and `allow_anonymous_access` fall back to the column
    /// defaults (enabled, writable, authenticated-only) when omitted.
    #[tool(name = "create_resource", annotations(title = "Create resource"))]
    async fn create_resource(
        &self,
        Parameters(params): Parameters<CreateResourceParams>,
    ) -> Result<Json<ResourceOut>, ErrorData> {
        let row = Resources::new(Arc::clone(&self.db))
            .create(params.into())
            .await
            .map_err(registry_error)?;
        Ok(Json(ResourceOut::from(row)))
    }

    /// Update a resource's metadata.
    ///
    /// Only the fields present in the call are changed; everything else
    /// keeps its current value.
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
        Ok(Json(UpdateResourceResult {
            found: row.is_some(),
            resource: row.map(ResourceOut::from),
        }))
    }

    /// Delete a resource, along with its fields and permissions.
    ///
    /// This does not touch the resource's records — it only removes the
    /// resource from the schema, so the underlying table stops being exposed
    /// through the API.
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
        Ok(Json(DeleteResult { deleted }))
    }

    /// Add a field to a resource.
    ///
    /// Covers all ten field types, including `relation` — pass `relations`
    /// to declare what a relation field points to. `enum` fields need a
    /// non-empty `enum_values`; `relation` fields need `relations`; every
    /// other type ignores both.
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
        Ok(Json(FieldOut::from(row)))
    }

    /// Update a field's definition.
    ///
    /// Only the properties present in the call are changed. Validation is
    /// applied against the field's *effective* type — its current type
    /// unless this call also changes `type`.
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
        Ok(Json(UpdateFieldResult {
            found: row.is_some(),
            field: row.map(FieldOut::from),
        }))
    }

    /// Remove a field from a resource.
    ///
    /// Existing records keep whatever data is already stored under this key
    /// — deleting the field only stops it from being part of the resource's
    /// schema going forward.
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
        Ok(Json(DeleteResult { deleted }))
    }

    /// Grant a role permission to perform an action on a resource.
    ///
    /// `role` is free text — there is no roles table, so this is the create
    /// verb for permissions rather than following the `create_*` naming the
    /// other schema tools use.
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
        Ok(Json(DeleteResult { deleted }))
    }
}

#[tool_handler]
impl ServerHandler for DatabaseService {}

/// Which plane of the API a tool belongs to.
///
/// Display grouping only — the protocol has no notion of it. Ordering here is
/// the order groups are listed in.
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
/// the server doesn't actually serve. `rmcp` types stay behind this boundary —
/// [`ToolInfo`] is plain data.
#[must_use]
pub fn tools() -> Vec<ToolInfo> {
    // `list_all` already sorts by name; the stable sort below only regroups, so
    // names stay alphabetical within each group.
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
/// writes data. Unknown names fall to [`ToolGroup::Data`], which is where a new
/// tool most often belongs.
fn group_of(name: &str) -> ToolGroup {
    match name {
        // No `create_role`: there is no roles table — `role` is a free-text
        // column on `permissions`, so nothing backs a dedicated tool for it.
        // No `create_relation`: `create_field` covers `relation`-typed
        // fields via its `relations` param, so a separate tool would just
        // duplicate it.
        "create_resource" | "update_resource" | "delete_resource" | "create_field"
        | "update_field" | "delete_field" | "grant_permission" | "update_permission"
        | "delete_permission" => ToolGroup::Schema,
        "create_api_key" | "export_definition" => ToolGroup::Admin,
        _ => ToolGroup::Data,
    }
}

/// A record as returned by the tools.
///
/// Mirrors [`db::Record`] minus `deleted_at`, which is always null here: the read
/// paths on the port skip soft-deleted rows entirely.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RecordOut {
    /// Primary key of the record.
    pub id: Uuid,
    /// When the record was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the record was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
    /// The record's user-defined fields, as a JSON object.
    pub data: Value,
}

impl From<Record> for RecordOut {
    fn from(record: Record) -> Self {
        Self {
            id: record.id,
            created_at: record.created_at,
            updated_at: record.updated_at,
            data: record.data,
        }
    }
}

/// Arguments for `get_record`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetRecordParams {
    /// Resource to read from, e.g. "contacts". Use the resource name as it
    /// appears in the API, not the physical table name.
    pub table: String,
    /// UUID of the record to fetch.
    pub id: Uuid,
}

/// Result of `get_record`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetRecordResult {
    /// Echo of the requested resource.
    pub table: String,
    /// False when no live record has this id — either it never existed or it was
    /// soft-deleted.
    pub found: bool,
    /// The record, or null when `found` is false.
    pub record: Option<RecordOut>,
}

/// Arguments for `list_records`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListRecordsParams {
    /// Resource to list, e.g. "contacts". Use the resource name as it appears in
    /// the API, not the physical table name.
    pub table: String,
    /// Conditions to apply, combined with AND. Omit for no filtering.
    #[serde(default)]
    pub filters: Vec<FilterParam>,
    /// Sort order. Defaults to newest-created first.
    #[serde(default)]
    pub sort: Option<SortParam>,
    /// Maximum records to return, from 1 to 1000. Defaults to 100; larger values
    /// are clamped to 1000 rather than rejected.
    #[serde(default)]
    pub limit: Option<i64>,
    /// Records to skip, for paging. Defaults to 0.
    #[serde(default)]
    pub offset: Option<i64>,
}

/// Result of `list_records`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListRecordsResult {
    /// Echo of the requested resource.
    pub table: String,
    /// How many records are in `records`.
    pub returned: usize,
    /// The limit actually applied, after defaulting and clamping.
    pub limit: i64,
    /// The offset actually applied.
    pub offset: i64,
    /// True when a full page came back, meaning another page may exist. Fetch it
    /// by re-running with `offset` advanced by `limit`.
    pub has_more: bool,
    /// The matching records.
    pub records: Vec<RecordOut>,
}

/// One condition against a key inside a record's `data` object.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FilterParam {
    /// Field to compare, named as it appears inside `data`. Must start with a
    /// letter or underscore and contain only letters, digits, and underscores.
    pub field: String,
    /// Comparison to apply.
    pub op: FilterOp,
    /// Value to compare against. Omit it for `is_null` and `is_not_null`; pass a
    /// JSON array for `in` and `nin`; pass a plain string for the text-matching
    /// operators. `contains`, `starts_with`, and `ends_with` escape SQL wildcards
    /// for you, so pass the literal text and no `%`.
    #[serde(default)]
    pub value: Option<Value>,
    /// How to interpret the stored field when comparing. Inferred from the JSON
    /// type of `value` when omitted (string to text, number to number, boolean to
    /// boolean). Set it to "timestamp" to range-compare RFC 3339 datetimes, which
    /// otherwise compare as text.
    #[serde(default)]
    pub kind: Option<ValueKind>,
}

/// Comparison operators, matching the `field__op=value` grammar of the HTTP API.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    /// Equal to `value`.
    Eq,
    /// Not equal to `value`.
    Neq,
    /// Greater than `value`.
    Gt,
    /// Greater than or equal to `value`.
    Gte,
    /// Less than `value`.
    Lt,
    /// Less than or equal to `value`.
    Lte,
    /// One of the values in the `value` array.
    In,
    /// None of the values in the `value` array.
    Nin,
    /// The field is absent from `data`. Takes no `value`.
    IsNull,
    /// The field is present in `data`. Takes no `value`.
    IsNotNull,
    /// Case-sensitive SQL LIKE. `value` is a raw pattern — you own the `%` and `_`
    /// wildcards. Prefer `contains` / `starts_with` / `ends_with`.
    Like,
    /// Case-insensitive SQL ILIKE. `value` is a raw pattern, as with `like`.
    Ilike,
    /// Case-insensitive substring match. Wildcards in `value` are escaped.
    Contains,
    /// Case-insensitive prefix match. Wildcards in `value` are escaped.
    StartsWith,
    /// Case-insensitive suffix match. Wildcards in `value` are escaped.
    EndsWith,
}

/// How a field's stored JSON value is cast before comparing.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    /// Compare as text. The default, and the only option for string fields.
    Text,
    /// Compare numerically, so `gt`/`lt` order 9 before 10.
    Number,
    /// Compare as a boolean.
    Boolean,
    /// Compare as an RFC 3339 timestamp, so `gt`/`lt` order chronologically.
    Timestamp,
}

/// Sort order for `list_records`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SortParam {
    /// Field to sort by, named as it appears inside `data`.
    pub field: String,
    /// Direction. Defaults to ascending.
    #[serde(default)]
    pub direction: SortDirection,
    /// How to interpret the field when ordering. Defaults to text, which sorts
    /// numbers lexically — set "number" or "timestamp" when that matters.
    #[serde(default)]
    pub kind: Option<ValueKind>,
}

/// Sort direction. Records with the field missing sort last either way.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    /// Smallest / earliest first.
    #[default]
    Asc,
    /// Largest / latest first.
    Desc,
}

impl From<ValueKind> for FieldKind {
    fn from(kind: ValueKind) -> Self {
        match kind {
            ValueKind::Text => Self::Text,
            ValueKind::Number => Self::Number,
            ValueKind::Boolean => Self::Boolean,
            ValueKind::Timestamp => Self::Timestamp,
        }
    }
}

impl From<SortDirection> for DbDirection {
    fn from(direction: SortDirection) -> Self {
        match direction {
            SortDirection::Asc => Self::Asc,
            SortDirection::Desc => Self::Desc,
        }
    }
}

impl From<FilterOp> for DbFilterOp {
    fn from(op: FilterOp) -> Self {
        match op {
            FilterOp::Eq => Self::Eq,
            FilterOp::Neq => Self::Neq,
            FilterOp::Gt => Self::Gt,
            FilterOp::Gte => Self::Gte,
            FilterOp::Lt => Self::Lt,
            FilterOp::Lte => Self::Lte,
            FilterOp::In => Self::In,
            FilterOp::Nin => Self::Nin,
            FilterOp::IsNull => Self::IsNull,
            FilterOp::IsNotNull => Self::IsNotNull,
            FilterOp::Like => Self::Like,
            FilterOp::Ilike => Self::ILike,
            FilterOp::Contains => Self::Contains,
            FilterOp::StartsWith => Self::StartsWith,
            FilterOp::EndsWith => Self::EndsWith,
        }
    }
}

impl SortParam {
    fn into_db(self) -> DbSort {
        DbSort {
            field: self.field,
            kind: self.kind.map_or(FieldKind::Text, FieldKind::from),
            direction: self.direction.into(),
        }
    }
}

impl FilterParam {
    /// Translate one tool-level filter into the port's [`DbFilter`].
    ///
    /// The `Err` string is user-facing: it goes straight back to the model as an
    /// `invalid_params` message, so it has to say what to send instead.
    fn into_db(self) -> Result<DbFilter, String> {
        let kind = self.resolve_kind();
        let value = build_filter_value(self.op, kind, self.value.as_ref(), &self.field)?;
        Ok(DbFilter {
            field: self.field,
            kind,
            op: self.op.into(),
            value,
        })
    }

    /// Explicit `kind` wins; otherwise read it off the JSON type of `value` so the
    /// common cases need no annotation at all. Arrays probe their first item, so
    /// `in` over numbers still casts numerically. `Timestamp` is only ever
    /// reachable by asking for it — an RFC 3339 string is indistinguishable from
    /// any other string here.
    fn resolve_kind(&self) -> FieldKind {
        if let Some(kind) = self.kind {
            return kind.into();
        }
        let probe = match &self.value {
            Some(Value::Array(items)) => items.first(),
            other => other.as_ref(),
        };
        match probe {
            Some(Value::Number(_)) => FieldKind::Number,
            Some(Value::Bool(_)) => FieldKind::Boolean,
            _ => FieldKind::Text,
        }
    }
}

/// Assemble the port query, applying the documented defaults and bounds.
fn build_query(
    filters: Vec<FilterParam>,
    sort: Option<SortParam>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<DbListQuery, String> {
    // Above the cap clamps rather than erroring, so a caller probing for
    // "everything" gets a page instead of a failure. Below one is a bug.
    let limit = match limit {
        Some(n) if n >= 1 => n.min(MAX_LIMIT),
        Some(n) => return Err(format!("`limit` must be at least 1 (got {n})")),
        None => DEFAULT_LIMIT,
    };
    let offset = match offset {
        Some(n) if n >= 0 => n,
        Some(n) => return Err(format!("`offset` must not be negative (got {n})")),
        None => 0,
    };

    let filters = filters
        .into_iter()
        .map(FilterParam::into_db)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(DbListQuery {
        filters,
        sort: sort.map(SortParam::into_db),
        limit,
        offset,
    })
}

/// Coerce the caller's JSON `value` into the port's filter value for `op`.
fn build_filter_value(
    op: FilterOp,
    kind: FieldKind,
    value: Option<&Value>,
    field: &str,
) -> Result<DbFilterValue, String> {
    match op {
        // Presence checks carry no payload; any `value` sent along is ignored.
        FilterOp::IsNull | FilterOp::IsNotNull => Ok(DbFilterValue::None),
        FilterOp::In | FilterOp::Nin => list_value(value, field),
        // `like`/`ilike` are pass-through: the caller owns the pattern syntax and
        // the burden of escaping. The wrapped forms below do it for them.
        FilterOp::Like | FilterOp::Ilike => text_value(value, field).map(DbFilterValue::Text),
        FilterOp::Contains => text_value(value, field)
            .map(|raw| DbFilterValue::Text(format!("%{}%", escape_like_pattern(&raw)))),
        FilterOp::StartsWith => text_value(value, field)
            .map(|raw| DbFilterValue::Text(format!("{}%", escape_like_pattern(&raw)))),
        FilterOp::EndsWith => text_value(value, field)
            .map(|raw| DbFilterValue::Text(format!("%{}", escape_like_pattern(&raw)))),
        FilterOp::Eq
        | FilterOp::Neq
        | FilterOp::Gt
        | FilterOp::Gte
        | FilterOp::Lt
        | FilterOp::Lte => match kind {
            FieldKind::Number => number_value(value, field).map(DbFilterValue::Number),
            FieldKind::Boolean => bool_value(value, field).map(DbFilterValue::Bool),
            // Timestamps bind as text and are cast to `timestamptz` in the SQL the
            // port builds, so they take the same path as plain text.
            FieldKind::Text | FieldKind::Timestamp => {
                text_value(value, field).map(DbFilterValue::Text)
            }
        },
    }
}

/// The list side of `in`/`nin`. Items are kept as strings; the port casts the
/// resulting `text[]` to the element type implied by the filter's kind.
fn list_value(value: Option<&Value>, field: &str) -> Result<DbFilterValue, String> {
    let Some(Value::Array(items)) = value else {
        return Err(format!(
            "filter on {field:?}: `in` and `nin` need `value` to be a JSON array"
        ));
    };
    if items.is_empty() {
        return Err(format!(
            "filter on {field:?}: `in` and `nin` need a non-empty array"
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let scalar = scalar_to_string(item).ok_or_else(|| {
            format!(
                "filter on {field:?}: `value` item at index {index} must be a string, \
                number, or boolean"
            )
        })?;
        out.push(scalar);
    }
    Ok(DbFilterValue::List(out))
}

fn text_value(value: Option<&Value>, field: &str) -> Result<String, String> {
    let value = require_value(value, field)?;
    scalar_to_string(value)
        .ok_or_else(|| format!("filter on {field:?}: `value` must be a string, number, or boolean"))
}

fn number_value(value: Option<&Value>, field: &str) -> Result<f64, String> {
    match require_value(value, field)? {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| format!("filter on {field:?}: {n} is not representable as a number")),
        // A number written as a string is accepted: models routinely quote them.
        Value::String(s) => s
            .parse::<f64>()
            .map_err(|_| format!("filter on {field:?}: expected a number, got {s:?}")),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => Err(format!(
            "filter on {field:?}: expected a number (set `kind` if this field is not numeric)"
        )),
    }
}

fn bool_value(value: Option<&Value>, field: &str) -> Result<bool, String> {
    match require_value(value, field)? {
        Value::Bool(b) => Ok(*b),
        Value::String(s) => match s.as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(format!(
                "filter on {field:?}: expected true or false, got {s:?}"
            )),
        },
        Value::Null | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            Err(format!("filter on {field:?}: expected true or false"))
        }
    }
}

fn require_value<'v>(value: Option<&'v Value>, field: &str) -> Result<&'v Value, String> {
    value.ok_or_else(|| format!("filter on {field:?}: this operator needs a `value`"))
}

/// Render a JSON scalar as the text the port compares against. Containers have no
/// sensible text form, so they are rejected rather than stringified.
fn scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

/// Escape `%`, `_`, and `\` in a caller-supplied value so it is treated as a
/// literal substring by Postgres LIKE/ILIKE (whose default escape character is
/// `\`). Used by `contains` / `starts_with` / `ends_with` so callers never have to
/// know SQL wildcard syntax. Mirrors the HTTP parser's helper of the same name.
fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Map a port error onto the error the MCP client sees.
///
/// A misspelled `table` isn't distinguishable here: [`db::safe_table_name`]
/// coerces any string into an identifier and never fails, so a typo comes back
/// from Postgres as `Backend("… relation \"_typo\" does not exist …")`. Passing
/// that text through is what lets the model correct itself.
fn db_error(table: &str, err: &DatabaseError) -> ErrorData {
    match err {
        // An unusable field name is the caller's mistake, and the message tells
        // the model exactly what shape to send instead.
        DatabaseError::InvalidJsonKey(key) => ErrorData::invalid_params(
            format!(
                "{key:?} is not a usable field name: use letters, digits, and underscores, \
                starting with a letter or underscore"
            ),
            None,
        ),
        DatabaseError::UniqueViolation { .. }
        | DatabaseError::ForeignKeyViolation { .. }
        | DatabaseError::NotNullViolation { .. }
        | DatabaseError::CheckViolation { .. }
        | DatabaseError::Backend(_) => {
            ErrorData::internal_error(format!("query against {table:?} failed: {err}"), None)
        }
    }
}

/// Resolve a resource name-or-UUID into its id.
///
/// Mirrors `get_record`/`list_records`'s `table: String` convention: MCP
/// callers work with resource names, not UUIDs, so every schema-mutation
/// tool that identifies a resource takes `resource: String` and resolves it
/// through here via [`db::Resources::find`], which already accepts either
/// form.
async fn resolve_resource_id(db: &Arc<dyn Database>, id_or_name: &str) -> Result<Uuid, ErrorData> {
    let found = db::Resources::new(Arc::clone(db))
        .find(id_or_name)
        .await
        .map_err(|err| registry_error(RegistryError::from(err)))?;

    found
        .map(|found| found.resource.id)
        .ok_or_else(|| ErrorData::invalid_params(format!("no such resource: {id_or_name:?}"), None))
}

/// Map a [`registry::RegistryError`] onto the error the MCP client sees.
///
/// `NotFound` and `Validation` are caller mistakes the model can act on, so
/// both come back as `invalid_params`. `Validation` additionally carries the
/// full list of failed checks in `data` — `ValidationErrors` can hold more
/// than one violation (e.g. a bad `type` *and* a missing `relations.field`
/// at once), and surfacing only the first would make the model fix issues
/// one round trip at a time instead of all at once. The four structured
/// `Database` constraint variants are likewise caller mistakes (a duplicate
/// name, a dangling `resource_id`, …); anything else — an unclassified
/// backend failure, or a `serde_json` round-trip failure while shaping
/// `relations`/`filters`/`fields` into jsonb — is ours, not the caller's, so
/// it's `internal_error`.
fn registry_error(err: RegistryError) -> ErrorData {
    let message = err.to_string();
    match err {
        RegistryError::Validation(errors) => {
            let details: Vec<Value> = errors
                .errors
                .into_iter()
                .map(|e| json!({ "field": e.field, "code": e.code, "message": e.message }))
                .collect();
            ErrorData::invalid_params(message, Some(json!({ "errors": details })))
        }
        // `NotFound` and the four structured constraint violations are all
        // caller mistakes and get the identical `invalid_params` shape, so
        // they're merged into one arm rather than repeating the call.
        RegistryError::NotFound
        | RegistryError::Database(
            db::Error::UniqueViolation { .. }
            | db::Error::ForeignKeyViolation { .. }
            | db::Error::NotNullViolation { .. }
            | db::Error::CheckViolation { .. },
        ) => ErrorData::invalid_params(message, None),
        RegistryError::Database(_) | RegistryError::Json(_) => {
            ErrorData::internal_error(message, None)
        }
    }
}

/// Target of a `relation`-typed field's relationship.
///
/// Shaped as its own object (rather than a raw JSON blob) so the tool
/// schema documents `resource`/`field`/`type` individually — an MCP client
/// renders each doc comment for the model, where a bare `Value` param would
/// show up as an opaque, undocumented object.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RelationParam {
    /// Name of the resource this field relates to.
    pub resource: String,
    /// Name of the field on the target resource this relation points to
    /// (commonly "id").
    pub field: String,
    /// Cardinality of the relationship: "many-to-one", "one-to-many", or
    /// "many-to-many".
    #[serde(rename = "type")]
    pub cardinality: String,
}

impl RelationParam {
    /// Shape into the jsonb object `registry::Fields` expects under
    /// `relations`.
    fn into_value(self) -> Value {
        json!({
            "resource": self.resource,
            "field": self.field,
            "type": self.cardinality,
        })
    }
}

/// Arguments for `create_resource`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateResourceParams {
    /// Name of the new resource, used as its identifier everywhere else in
    /// this tool surface (the `table`/`resource` arguments). Must start
    /// with a letter or underscore and contain only letters, digits, and
    /// underscores; 63 characters or fewer.
    pub name: String,
    /// Human-readable description of what the resource is for. Omit for
    /// none.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether the resource is exposed through the API. Defaults to `true`.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Whether writes to the resource are rejected. Defaults to `false`.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// Whether unauthenticated callers may read the resource. Defaults to
    /// `false`.
    #[serde(default)]
    pub allow_anonymous_access: Option<bool>,
}

impl From<CreateResourceParams> for types::CreateResourceInput {
    fn from(params: CreateResourceParams) -> Self {
        Self {
            name: params.name,
            description: params.description,
            enabled: params.enabled,
            read_only: params.read_only,
            allow_anonymous_access: params.allow_anonymous_access,
        }
    }
}

/// Arguments for `update_resource`.
#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateResourceParams {
    /// Resource to update, by name or UUID.
    pub resource: String,
    /// New description. Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub description: Option<Option<String>>,
    /// Whether the resource is exposed through the API. Omit to leave
    /// unchanged.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Whether writes to the resource are rejected. Omit to leave
    /// unchanged.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// Whether unauthenticated callers may read the resource. Omit to
    /// leave unchanged.
    #[serde(default)]
    pub allow_anonymous_access: Option<bool>,
}

impl From<UpdateResourceParams> for types::UpdateResourceInput {
    fn from(params: UpdateResourceParams) -> Self {
        Self {
            description: params.description,
            enabled: params.enabled,
            read_only: params.read_only,
            allow_anonymous_access: params.allow_anonymous_access,
        }
    }
}

/// Result of `update_resource`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateResourceResult {
    /// False when no resource matches — since `resource` is already
    /// resolved to an id before the update runs, this only happens if the
    /// resource was deleted between the two calls.
    pub found: bool,
    /// The updated resource, or null when `found` is false.
    pub resource: Option<ResourceOut>,
}

/// Arguments for `delete_resource`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeleteResourceParams {
    /// Resource to delete, by name or UUID.
    pub resource: String,
}

/// Arguments for `create_field`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateFieldParams {
    /// Resource the field belongs to, by name or UUID.
    pub resource: String,
    /// Field name, as it will appear as a key inside each record's `data`
    /// object. Must start with a letter or underscore and contain only
    /// letters, digits, and underscores; 63 characters or fewer.
    pub name: String,
    /// One of "string", "number", "boolean", "datetime", "timestamp",
    /// "json", "uuid", "text", "enum", "relation".
    #[serde(rename = "type")]
    pub field_type: String,
    /// Whether the field must be present on every record. Defaults to
    /// `false`.
    #[serde(default)]
    pub required: Option<bool>,
    /// Whether records can be sorted by this field. Defaults to `false`.
    #[serde(default)]
    pub sortable: Option<bool>,
    /// Whether records can be filtered by this field. Defaults to `false`.
    #[serde(default)]
    pub searchable: Option<bool>,
    /// Whether the field's value must be unique across the resource.
    /// Defaults to `false`.
    #[serde(default)]
    pub unique: Option<bool>,
    /// Human-readable label for the field. Omit for none.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Human-readable description of what the field holds. Omit for none.
    #[serde(default)]
    pub description: Option<String>,
    /// MIME type hint for the field's stored value (e.g. for a file/blob
    /// field). Omit for none.
    #[serde(default)]
    pub content_type: Option<String>,
    /// Default value applied when a record omits this field. Omit for
    /// none.
    #[serde(default)]
    pub default_value: Option<Value>,
    /// Allowed values. Required and non-empty when `type` is "enum";
    /// ignored otherwise.
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    /// Extra validation rules applied to the field's value on write. Omit
    /// for none.
    #[serde(default)]
    pub validations: Option<Vec<Value>>,
    /// Description of how the field's value is computed, for generated
    /// fields. Omit for none.
    #[serde(default)]
    pub generated_from: Option<Value>,
    /// Target of the relationship. Required when `type` is "relation";
    /// ignored otherwise.
    #[serde(default)]
    pub relations: Option<RelationParam>,
}

impl CreateFieldParams {
    /// Shape into the registry's create DTO once `resource` has been
    /// resolved to an id.
    fn into_input(self, resource_id: Uuid) -> types::CreateFieldInput {
        types::CreateFieldInput {
            resource_id,
            name: self.name,
            field_type: self.field_type,
            required: self.required,
            sortable: self.sortable,
            searchable: self.searchable,
            unique: self.unique,
            display_name: self.display_name,
            description: self.description,
            content_type: self.content_type,
            default_value: self.default_value,
            enum_values: self.enum_values,
            validations: self.validations,
            generated_from: self.generated_from,
            relations: self.relations.map(RelationParam::into_value),
        }
    }
}

/// Arguments for `update_field`.
#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateFieldParams {
    /// UUID of the field to update.
    pub field_id: Uuid,
    /// New field type, one of "string", "number", "boolean", "datetime",
    /// "timestamp", "json", "uuid", "text", "enum", "relation". Validation
    /// of `enum_values`/`relations` is checked against this when present,
    /// or against the field's current type otherwise. Omit to leave
    /// unchanged.
    #[serde(default, rename = "type")]
    pub field_type: Option<String>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub required: Option<bool>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub sortable: Option<bool>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub searchable: Option<bool>,
    /// Omit to leave unchanged.
    #[serde(default)]
    pub unique: Option<bool>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub display_name: Option<Option<String>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub description: Option<Option<String>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub content_type: Option<Option<String>>,
    /// Omit to leave unchanged. This column has no PATCH-clear state — pass
    /// a value or omit the key.
    #[serde(default)]
    pub default_value: Option<Value>,
    /// Omit to leave unchanged. This column has no PATCH-clear state — pass
    /// a value or omit the key.
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    /// Omit to leave unchanged. This column has no PATCH-clear state — pass
    /// a value or omit the key.
    #[serde(default)]
    pub validations: Option<Vec<Value>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub generated_from: Option<Option<Value>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub relations: Option<Option<RelationParam>>,
}

impl From<UpdateFieldParams> for types::UpdateFieldInput {
    fn from(params: UpdateFieldParams) -> Self {
        Self {
            field_type: params.field_type,
            required: params.required,
            sortable: params.sortable,
            searchable: params.searchable,
            unique: params.unique,
            display_name: params.display_name,
            description: params.description,
            content_type: params.content_type,
            default_value: params.default_value,
            enum_values: params.enum_values,
            validations: params.validations,
            generated_from: params.generated_from,
            relations: params
                .relations
                .map(|inner| inner.map(RelationParam::into_value)),
        }
    }
}

/// Result of `update_field`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateFieldResult {
    /// False when no field matches `field_id`.
    pub found: bool,
    /// The updated field, or null when `found` is false.
    pub field: Option<FieldOut>,
}

/// Arguments for `delete_field`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeleteFieldParams {
    /// UUID of the field to delete.
    pub field_id: Uuid,
}

/// Arguments for `grant_permission`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GrantPermissionParams {
    /// Resource the permission applies to, by name or UUID.
    pub resource: String,
    /// Role this permission grants access to. Free text — there is no
    /// roles table, so any string your auth layer produces as a role is
    /// valid (e.g. "editor", "admin").
    pub role: String,
    /// Action this permission allows: "create", "read", "update", or
    /// "delete".
    pub action: String,
    /// Field names this permission covers. Empty means the grant covers no
    /// fields, which functionally denies the action.
    #[serde(default)]
    pub fields: Vec<String>,
    /// Row-level filter conditions restricting which records the grant
    /// applies to. Omit for no restriction.
    #[serde(default)]
    pub filters: Option<Vec<Value>>,
    /// Extra authorization checks evaluated alongside the grant. Omit for
    /// none.
    #[serde(default)]
    pub checks: Option<Vec<Value>>,
}

impl GrantPermissionParams {
    /// Shape into the registry's create DTO once `resource` has been
    /// resolved to an id.
    fn into_input(self, resource_id: Uuid) -> types::CreatePermissionInput {
        types::CreatePermissionInput {
            resource_id,
            role: self.role,
            action: self.action,
            fields: self.fields,
            filters: self.filters,
            checks: self.checks,
        }
    }
}

/// Arguments for `update_permission`.
#[allow(clippy::option_option)] // outer Some = update column; inner None = SQL NULL
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdatePermissionParams {
    /// UUID of the permission to update.
    pub permission_id: Uuid,
    /// New role. Omit to leave unchanged.
    #[serde(default)]
    pub role: Option<String>,
    /// New action: "create", "read", "update", or "delete". Omit to leave
    /// unchanged.
    #[serde(default)]
    pub action: Option<String>,
    /// New field list, replacing the existing one entirely. Omit to leave
    /// unchanged.
    #[serde(default)]
    pub fields: Option<Vec<String>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub filters: Option<Option<Vec<Value>>>,
    /// Omit to leave unchanged; pass `null` to clear.
    #[serde(default, deserialize_with = "types::some")]
    pub checks: Option<Option<Vec<Value>>>,
}

impl From<UpdatePermissionParams> for types::UpdatePermissionInput {
    fn from(params: UpdatePermissionParams) -> Self {
        Self {
            role: params.role,
            action: params.action,
            fields: params.fields,
            filters: params.filters,
            checks: params.checks,
        }
    }
}

/// Result of `update_permission`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdatePermissionResult {
    /// False when no permission matches `permission_id`.
    pub found: bool,
    /// The updated permission, or null when `found` is false.
    pub permission: Option<PermissionOut>,
}

/// Arguments for `delete_permission`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeletePermissionParams {
    /// UUID of the permission to delete.
    pub permission_id: Uuid,
}

/// Result of `delete_resource`, `delete_field`, and `delete_permission`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeleteResult {
    /// True when a row was actually removed. False means nothing matched
    /// the given id — deleting an already-deleted or nonexistent row is not
    /// an error.
    pub deleted: bool,
}

/// A resource as returned by the schema tools.
///
/// Mirrors [`db::ResourceRow`] field-for-field.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ResourceOut {
    /// Primary key of the resource.
    pub id: Uuid,
    /// The resource's name, as used in `table`/`resource` arguments
    /// elsewhere in this tool surface.
    pub name: String,
    /// Human-readable description, if any.
    pub description: Option<String>,
    /// Whether the resource is exposed through the API.
    pub enabled: bool,
    /// Whether writes to the resource are rejected.
    pub read_only: bool,
    /// Whether unauthenticated callers may read the resource.
    pub allow_anonymous_access: bool,
    /// When the resource was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the resource was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<db::ResourceRow> for ResourceOut {
    fn from(row: db::ResourceRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            description: row.description,
            enabled: row.enabled,
            read_only: row.read_only,
            allow_anonymous_access: row.allow_anonymous_access,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A field as returned by the schema tools.
///
/// Mirrors [`db::FieldRow`] field-for-field.
#[allow(clippy::struct_excessive_bools)] // mirrors the `fields` table columns 1:1
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FieldOut {
    /// Primary key of the field.
    pub id: Uuid,
    /// UUID of the resource the field belongs to.
    pub resource_id: Uuid,
    /// Field name, as it appears as a key inside each record's `data`
    /// object.
    pub name: String,
    /// One of "string", "number", "boolean", "datetime", "timestamp",
    /// "json", "uuid", "text", "enum", "relation".
    pub field_type: String,
    /// Whether the field must be present on every record.
    pub required: bool,
    /// Whether records can be sorted by this field.
    pub sortable: bool,
    /// Whether records can be filtered by this field.
    pub searchable: bool,
    /// Whether the field's value must be unique across the resource.
    pub is_unique: bool,
    /// Human-readable label, if any.
    pub display_name: Option<String>,
    /// Human-readable description, if any.
    pub description: Option<String>,
    /// MIME type hint for the field's stored value, if any.
    pub content_type: Option<String>,
    /// Default value applied when a record omits this field, if any.
    pub default_value: Option<Value>,
    /// Allowed values, when `field_type` is "enum".
    pub enum_values: Option<Value>,
    /// Extra validation rules applied to the field's value on write, if
    /// any.
    pub validations: Option<Value>,
    /// Description of how the field's value is computed, for generated
    /// fields.
    pub generated_from: Option<Value>,
    /// Target of the relationship, when `field_type` is "relation".
    pub relations: Option<Value>,
    /// When the field was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the field was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<db::FieldRow> for FieldOut {
    fn from(row: db::FieldRow) -> Self {
        Self {
            id: row.id,
            resource_id: row.resource_id,
            name: row.name,
            field_type: row.field_type,
            required: row.required,
            sortable: row.sortable,
            searchable: row.searchable,
            is_unique: row.is_unique,
            display_name: row.display_name,
            description: row.description,
            content_type: row.content_type,
            default_value: row.default_value,
            enum_values: row.enum_values,
            validations: row.validations,
            generated_from: row.generated_from,
            relations: row.relations,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A permission as returned by the schema tools.
///
/// Mirrors [`db::PermissionRow`] field-for-field.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PermissionOut {
    /// Primary key of the permission.
    pub id: Uuid,
    /// UUID of the resource the permission applies to.
    pub resource_id: Uuid,
    /// Role this permission grants access to.
    pub role: String,
    /// Action this permission allows.
    pub action: String,
    /// Field names this permission covers.
    pub fields: Value,
    /// Row-level filter conditions restricting which records the grant
    /// applies to, if any.
    pub filters: Option<Value>,
    /// Extra authorization checks evaluated alongside the grant, if any.
    pub checks: Option<Value>,
    /// When the permission was created (RFC 3339).
    pub created_at: DateTime<Utc>,
    /// When the permission was last updated (RFC 3339).
    pub updated_at: DateTime<Utc>,
}

impl From<db::PermissionRow> for PermissionOut {
    fn from(row: db::PermissionRow) -> Self {
        Self {
            id: row.id,
            resource_id: row.resource_id,
            role: row.role,
            action: row.action,
            fields: row.fields,
            filters: row.filters,
            checks: row.checks,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use rmcp::model::ErrorCode;
    use serde_json::json;
    use uuid::Uuid;

    use super::{
        CreateResourceParams, DatabaseService, DbFilterValue, DeleteFieldParams, FieldKind,
        FilterOp, FilterParam, RegistryError, ToolGroup, UpdateFieldParams, Value, ValueKind,
        build_query, group_of, registry_error, tools,
    };

    /// Every tool the router registers, alphabetized — `list_all` already
    /// sorts by name (see the doc on [`super::tools`]), so this doubles as
    /// the expected order for [`the_catalog_mirrors_the_router`].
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

    /// The tool attributes are built by the `#[tool]` macro, which rejects any
    /// parameter type whose schema isn't a JSON object — so this also proves
    /// every schema is well-formed, not just present.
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

    /// `get_record`/`list_records` keep the `table` convention the schema
    /// tools deliberately diverge from (they take `resource`, `field_id`, or
    /// `permission_id` instead — see the module doc).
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

    /// `tools()` must mirror the router exactly — a listing that drifts from what
    /// the server actually serves is worse than no listing.
    #[test]
    fn the_catalog_mirrors_the_router() {
        let listed = tools();
        let registered = DatabaseService::tool_router().list_all();

        assert_eq!(listed.len(), registered.len());
        let mut names: Vec<_> = listed.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ALL_TOOL_NAMES);

        // Groups come out in declaration order, and names stay sorted inside one.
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

    /// `create_role` and `create_relation` were never built — see the
    /// comment on `group_of` — so an unrecognized name falls to `Data`, same
    /// as any other unknown tool.
    #[test]
    fn there_is_no_create_role_or_create_relation() {
        assert_eq!(group_of("create_role"), ToolGroup::Data);
        assert_eq!(group_of("create_relation"), ToolGroup::Data);
    }

    #[test]
    fn create_resource_params_convert_to_the_registry_input() {
        let params = CreateResourceParams {
            name: "posts".to_owned(),
            description: Some("Blog posts".to_owned()),
            enabled: Some(true),
            read_only: None,
            allow_anonymous_access: None,
        };
        let input = types::CreateResourceInput::from(params);
        assert_eq!(input.name, "posts");
        assert_eq!(input.description.as_deref(), Some("Blog posts"));
        assert_eq!(input.enabled, Some(true));
        assert_eq!(input.read_only, None);
    }

    #[test]
    fn update_field_params_convert_relations_from_object_to_value() {
        let params = UpdateFieldParams {
            field_id: Uuid::nil(),
            field_type: Some("relation".to_owned()),
            required: None,
            sortable: None,
            searchable: None,
            unique: None,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: Some(Some(super::RelationParam {
                resource: "users".to_owned(),
                field: "id".to_owned(),
                cardinality: "many-to-one".to_owned(),
            })),
        };
        let input = types::UpdateFieldInput::from(params);
        assert_eq!(
            input.relations,
            Some(Some(json!({
                "resource": "users",
                "field": "id",
                "type": "many-to-one",
            })))
        );
    }

    #[test]
    fn update_field_params_clear_relations_stays_a_clear() {
        let params = UpdateFieldParams {
            field_id: Uuid::nil(),
            field_type: None,
            required: None,
            sortable: None,
            searchable: None,
            unique: None,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: Some(None),
        };
        let input = types::UpdateFieldInput::from(params);
        assert_eq!(input.relations, Some(None));
    }

    #[test]
    fn delete_field_params_carry_only_the_id() {
        let id = Uuid::nil();
        let params = DeleteFieldParams { field_id: id };
        assert_eq!(params.field_id, id);
    }

    #[test]
    fn registry_not_found_is_invalid_params() {
        let err = registry_error(RegistryError::NotFound);
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert!(err.data.is_none());
    }

    #[test]
    fn registry_validation_is_invalid_params_with_the_full_error_list_in_data() {
        let errors = validation::ValidationErrors {
            errors: vec![
                validation::FieldError {
                    field: "name".to_owned(),
                    code: "required",
                    message: "name is required".to_owned(),
                },
                validation::FieldError {
                    field: "description".to_owned(),
                    code: "max_length",
                    message: "description is too long".to_owned(),
                },
            ],
        };
        let err = registry_error(RegistryError::Validation(errors));
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        let data = err.data.expect("validation errors carry `data`");
        let errors = data["errors"].as_array().expect("errors is an array");
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0]["field"], "name");
        assert_eq!(errors[0]["code"], "required");
        assert_eq!(errors[1]["field"], "description");
    }

    #[test]
    fn registry_constraint_violations_are_invalid_params() {
        for db_err in [
            db::Error::UniqueViolation {
                constraint: Some("resources_name_key".to_owned()),
                detail: None,
            },
            db::Error::ForeignKeyViolation {
                constraint: None,
                detail: None,
            },
            db::Error::NotNullViolation { column: None },
            db::Error::CheckViolation { constraint: None },
        ] {
            let err = registry_error(RegistryError::Database(db_err));
            assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        }
    }

    #[test]
    fn registry_unclassified_database_errors_are_internal() {
        let err = registry_error(RegistryError::Database(db::Error::InvalidJsonKey(
            "bad key".to_owned(),
        )));
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
    }

    #[test]
    fn registry_json_errors_are_internal() {
        // `serde_json::Error` has no public constructor, so exercise the
        // conversion the way production code actually produces one: a
        // failed round-trip through `serde_json::from_str`.
        let json_err = serde_json::from_str::<Value>("not json").unwrap_err();
        let err = registry_error(RegistryError::Json(json_err));
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
    }

    fn filter(field: &str, op: FilterOp, value: Option<Value>) -> FilterParam {
        FilterParam {
            field: field.to_owned(),
            op,
            value,
            kind: None,
        }
    }

    #[test]
    fn limit_defaults_and_clamps() {
        assert_eq!(build_query(vec![], None, None, None).unwrap().limit, 100);
        assert_eq!(
            build_query(vec![], None, Some(5000), None).unwrap().limit,
            1000
        );
        assert!(build_query(vec![], None, Some(0), None).is_err());
        assert!(build_query(vec![], None, None, Some(-1)).is_err());
    }

    #[test]
    fn kind_is_inferred_from_the_value() {
        assert_eq!(
            filter("age", FilterOp::Gt, Some(json!(21))).resolve_kind(),
            FieldKind::Number
        );
        assert_eq!(
            filter("active", FilterOp::Eq, Some(json!(true))).resolve_kind(),
            FieldKind::Boolean
        );
        assert_eq!(
            filter("name", FilterOp::Eq, Some(json!("ada"))).resolve_kind(),
            FieldKind::Text
        );
        // Arrays probe their first item so `in` over numbers casts numerically.
        assert_eq!(
            filter("age", FilterOp::In, Some(json!([1, 2]))).resolve_kind(),
            FieldKind::Number
        );
    }

    #[test]
    fn text_operators_escape_wildcards() {
        let f = filter("name", FilterOp::Contains, Some(json!("100%_off")))
            .into_db()
            .unwrap();
        let DbFilterValue::Text(pattern) = f.value else {
            panic!("expected a text value");
        };
        assert_eq!(pattern, r"%100\%\_off%");
    }

    #[test]
    fn presence_operators_need_no_value() {
        let f = filter("nickname", FilterOp::IsNull, None)
            .into_db()
            .unwrap();
        assert!(matches!(f.value, DbFilterValue::None));
    }

    #[test]
    fn in_requires_a_non_empty_array_of_scalars() {
        assert!(
            filter("tag", FilterOp::In, Some(json!("a")))
                .into_db()
                .is_err()
        );
        assert!(
            filter("tag", FilterOp::In, Some(json!([])))
                .into_db()
                .is_err()
        );
        assert!(
            filter("tag", FilterOp::In, Some(json!([{}])))
                .into_db()
                .is_err()
        );
        assert!(
            filter("tag", FilterOp::In, Some(json!(["a", 2])))
                .into_db()
                .is_ok()
        );
    }

    #[test]
    fn quoted_numbers_are_accepted_when_the_kind_says_number() {
        let f = FilterParam {
            kind: Some(ValueKind::Number),
            ..filter("age", FilterOp::Gt, Some(json!("21")))
        }
        .into_db()
        .unwrap();
        assert!(matches!(f.value, DbFilterValue::Number(n) if (n - 21.0).abs() < f64::EPSILON));
    }
}
