//! The MCP tool surface over the [`db::Database`] port.
//!
//! Every tool here is a thin, read-only translation of one port method into a
//! schema-described request/response pair. The parameter types carry the
//! documentation an MCP client shows the model, so they are deliberately more
//! explicit than the port they wrap.
//!
//! Filter, sort, and paging semantics are ported from the HTTP query grammar in
//! `crates/api/src/http/list_query.rs` — the two planes must agree, so treat that
//! file as the source of truth when changing anything here.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use db::{
    Database, DatabaseError, DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort,
    FieldKind, Record,
};
use rmcp::{
    ErrorData, Json, ServerHandler, handler::server::wrapper::Parameters, tool, tool_handler,
    tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
}

#[tool_handler]
impl ServerHandler for DatabaseService {}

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        DatabaseService, DbFilterValue, FieldKind, FilterOp, FilterParam, Value, ValueKind,
        build_query,
    };

    /// The tool attributes are built by the `#[tool]` macro, which rejects any
    /// parameter type whose schema isn't a JSON object — so this also proves both
    /// schemas are well-formed, not just present.
    #[test]
    fn both_tools_are_registered_with_documented_schemas() {
        let tools = DatabaseService::tool_router().list_all();
        let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
        assert_eq!(names, ["get_record", "list_records"]);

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
            let properties = tool
                .input_schema
                .get("properties")
                .and_then(Value::as_object);
            assert!(
                properties.is_some_and(|p| p.contains_key("table")),
                "{} does not take a `table`",
                tool.name
            );
        }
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
