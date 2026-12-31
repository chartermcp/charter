//! The list query of `GET /v1/{resource}`: `field__operator=value` filters, `_sort`, paging and
//! `fields`, checked against what the caller may read before any SQL is built.

use std::sync::Arc;

use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Map, Value};

use super::error::{ApiError, ApiErrors};
use crate::support::registry::{FieldDef, FieldKind, ResourceDef};

pub const DEFAULT_LIMIT: i64 = 100;
pub const MAX_LIMIT: i64 = 1000;
pub const MAX_OFFSET: i64 = 100_000;
/// How many `field__op` filters one list accepts.
pub(crate) const MAX_FILTERS: usize = 20;
/// How many values `in` and `nin` accept.
pub(crate) const MAX_LIST_VALUES: usize = 100;
/// List parameters that are not filters.
const RESERVED_KEYS: [&str; 7] = [
    "fields",
    "include",
    "_limit",
    "_offset",
    "_sort",
    "reveal",
    "reveal_sensitive",
];

/// A value ready to bind, already converted to the type its column compares as.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Null,
    Text(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Uuid(Uuid),
    Timestamp(Timestamp),
    Json(serde_json::Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemColumn {
    Id,
    CreatedAt,
    UpdatedAt,
}

impl SystemColumn {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "id" => Some(Self::Id),
            "created_at" => Some(Self::CreatedAt),
            "updated_at" => Some(Self::UpdatedAt),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::CreatedAt => "created_at",
            Self::UpdatedAt => "updated_at",
        }
    }

    fn parse_value(self, raw: &str) -> Result<Arg, String> {
        match self {
            Self::Id => raw
                .parse::<Uuid>()
                .map(Arg::Uuid)
                .map_err(|_| format!("`{raw}` is not a valid UUID")),
            Self::CreatedAt | Self::UpdatedAt => raw
                .parse::<Timestamp>()
                .map(Arg::Timestamp)
                .map_err(|_| format!("`{raw}` is not an RFC 3339 timestamp such as 2026-01-15T10:30:00Z")),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Column {
    System(SystemColumn),
    Field(Arc<FieldDef>),
}

impl Column {
    pub fn name(&self) -> &str {
        match self {
            Self::System(column) => column.name(),
            Self::Field(field) => &field.name,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    In,
    Nin,
    IsNull,
    IsNotNull,
    Like,
    Ilike,
    Contains,
    StartsWith,
    EndsWith,
}

impl Op {
    /// Every operator the list parser accepts, in parameter order.
    pub(crate) const ALL: [Self; 15] = [
        Self::Eq,
        Self::Neq,
        Self::Gt,
        Self::Gte,
        Self::Lt,
        Self::Lte,
        Self::In,
        Self::Nin,
        Self::IsNull,
        Self::IsNotNull,
        Self::Like,
        Self::Ilike,
        Self::Contains,
        Self::StartsWith,
        Self::EndsWith,
    ];

    /// The query-string spelling, such as `gte` or `starts_with`.
    #[must_use]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Neq => "neq",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::In => "in",
            Self::Nin => "nin",
            Self::IsNull => "is_null",
            Self::IsNotNull => "is_not_null",
            Self::Like => "like",
            Self::Ilike => "ilike",
            Self::Contains => "contains",
            Self::StartsWith => "starts_with",
            Self::EndsWith => "ends_with",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.name() == raw)
    }

    fn is_pattern(self) -> bool {
        matches!(
            self,
            Self::Like | Self::Ilike | Self::Contains | Self::StartsWith | Self::EndsWith
        )
    }

    fn is_ordering(self) -> bool {
        matches!(self, Self::Gt | Self::Gte | Self::Lt | Self::Lte)
    }
}

#[derive(Clone, Debug)]
pub enum Operand {
    None,
    One(Arg),
    Many(Vec<Arg>),
}

#[derive(Clone, Debug)]
pub struct ClientFilter {
    pub column: Column,
    pub op: Op,
    pub operand: Operand,
}

#[derive(Clone, Debug)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

/// One list parameter's value. A query string carries text, which `in` and `nin` split on commas;
/// a list, as an MCP argument carries, keeps each value whole, commas and all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Param {
    Text(String),
    List(Vec<String>),
}

impl Param {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::List(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ListQuery {
    pub filters: Vec<ClientFilter>,
    pub sort: Option<Sort>,
    pub limit: i64,
    pub offset: i64,
    pub fields: Vec<String>,
    pub reveal: bool,
    /// Filters of which any one must match, from [`ListQueryBuilder::search`].
    pub search_any: Vec<ClientFilter>,
}

/// A list described with typed arguments, as the MCP and assistant tools and the console build it.
/// [`build`](Self::build) checks it exactly like a query string.
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct ListQueryBuilder {
    filters: Vec<(String, Param)>,
    sort: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    fields: Option<Vec<String>>,
    reveal: bool,
    search: Option<String>,
}

impl ListQueryBuilder {
    /// Add `field__operator` filters. A JSON list keeps each value whole, so a value may hold a
    /// comma, and anything else is one value. Parameters that are not filters are refused.
    pub fn filters(mut self, filters: Option<&Map<String, Value>>) -> Result<Self, ApiError> {
        for (key, value) in filters.into_iter().flatten() {
            if is_reserved(key) {
                return Err(ApiError::invalid_query_param(
                    key,
                    format!("`{key}` is not a filter; use the tool's own arguments for sorting, paging and fields"),
                ));
            }

            let param = match value {
                Value::Array(values) => Param::List(values.iter().map(filter_text).collect()),
                other => Param::Text(filter_text(other)),
            };
            self.filters.push((key.clone(), param));
        }

        Ok(self)
    }

    /// A field to sort by; a leading `-` sorts descending.
    pub fn sort(mut self, sort: impl Into<Option<String>>) -> Self {
        self.sort = sort.into();
        self
    }

    pub fn limit(mut self, limit: impl Into<Option<i64>>) -> Self {
        self.limit = limit.into();
        self
    }

    pub fn offset(mut self, offset: impl Into<Option<i64>>) -> Self {
        self.offset = offset.into();
        self
    }

    pub fn fields(mut self, fields: impl Into<Option<Vec<String>>>) -> Self {
        self.fields = fields.into();
        self
    }

    pub fn reveal(mut self, reveal: bool) -> Self {
        self.reveal = reveal;
        self
    }

    /// Keep records in which any readable searchable text field contains `term`.
    pub fn search(mut self, term: Option<&str>) -> Self {
        self.search = term.map(ToString::to_string);
        self
    }

    pub fn build(self, resource: &ResourceDef, readable: &[String]) -> Result<ListQuery, ApiErrors> {
        let text = |key: &str, value: String| (key.to_string(), Param::Text(value));
        let mut params = self.filters;

        params.extend(self.sort.map(|sort| text("_sort", sort)));
        params.extend(self.limit.map(|limit| text("_limit", limit.to_string())));
        params.extend(self.offset.map(|offset| text("_offset", offset.to_string())));
        params.extend(self.fields.map(|fields| text("fields", fields.join(","))));

        let mut list = ListQuery::from_params(params, resource, readable)?;
        list.reveal = self.reveal;
        if let Some(term) = self.search {
            list.search_any = readable_contains_filters(resource, readable, &term);
        }

        Ok(list)
    }
}

fn is_reserved(key: &str) -> bool {
    RESERVED_KEYS.contains(&key)
}

/// A filter value as the text a query string would carry for it.
fn filter_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The attributes a response carries: the `fields` parameter narrowed to what the caller may read.
///
/// `id`, `created_at` and `updated_at` may be named. They stay on every record and are not
/// selected as attributes, so `fields=id` still returns `data.id` with no custom attributes.
pub fn projection(
    raw: Option<&str>,
    resource: &ResourceDef,
    readable: &[String],
    errors: &mut Vec<ApiError>,
) -> Vec<String> {
    let Some(raw) = raw else {
        return bound(resource, readable);
    };

    let mut chosen = Vec::new();

    for name in raw.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        if SystemColumn::parse(name).is_some() {
            continue;
        }

        if !readable.iter().any(|field| field == name) || resource.field(name).is_none() {
            errors.push(not_readable("fields", name, readable));
        } else if !chosen.iter().any(|field| field == name) {
            chosen.push(name.to_string());
        }
    }

    chosen
}

/// The readable names that are bound fields of `resource`.
pub fn bound(resource: &ResourceDef, readable: &[String]) -> Vec<String> {
    readable
        .iter()
        .filter(|name| resource.field(name).is_some())
        .cloned()
        .collect()
}

fn not_readable(parameter: &str, name: &str, readable: &[String]) -> ApiError {
    let available = if readable.is_empty() {
        String::from("none")
    } else {
        readable.join(", ")
    };

    ApiError::forbidden(format!(
        "field `{name}` is not available to your role; readable fields: {available}"
    ))
    .parameter(parameter)
}

impl ListQuery {
    /// Start a list from typed arguments.
    pub fn builder() -> ListQueryBuilder {
        ListQueryBuilder::default()
    }

    pub fn parse(query: Option<&str>, resource: &ResourceDef, readable: &[String]) -> Result<Self, ApiErrors> {
        let params = form_urlencoded::parse(query.unwrap_or_default().as_bytes())
            .map(|(key, value)| (key.into_owned(), Param::Text(value.into_owned())));

        Self::from_params(params, resource, readable)
    }

    /// The list for parameters already split into keys and values, checked like a query string's.
    pub fn from_params(
        params: impl IntoIterator<Item = (String, Param)>,
        resource: &ResourceDef,
        readable: &[String],
    ) -> Result<Self, ApiErrors> {
        let mut errors = Vec::new();
        let mut list = Self {
            filters: Vec::new(),
            sort: None,
            limit: DEFAULT_LIMIT,
            offset: 0,
            fields: Vec::new(),
            reveal: false,
            search_any: Vec::new(),
        };
        let mut fields = None;
        let mut too_many = false;

        for (key, value) in params {
            match (key.as_str(), value.text()) {
                (reserved, None) if is_reserved(reserved) => {
                    errors.push(ApiError::invalid_query_param(
                        &key,
                        format!("`{key}` takes a single value"),
                    ));
                }
                ("fields", Some(text)) => fields = Some(text.to_owned()),
                ("reveal" | "reveal_sensitive", Some(text)) => {
                    list.reveal |= crate::support::sensitive::requested(Some(text));
                }
                ("include", Some(_)) => errors.push(ApiError::invalid_query_param(
                    "include",
                    "`include` is not supported yet",
                )),
                ("_limit", Some(text)) => match text.parse::<i64>() {
                    Ok(limit) if (1..=MAX_LIMIT).contains(&limit) => list.limit = limit,
                    _ => errors.push(ApiError::invalid_query_param(
                        "_limit",
                        format!("`_limit` must be a whole number from 1 to {MAX_LIMIT}"),
                    )),
                },
                ("_offset", Some(text)) => match text.parse::<i64>() {
                    Ok(offset) if (0..=MAX_OFFSET).contains(&offset) => list.offset = offset,
                    _ => errors.push(ApiError::invalid_query_param(
                        "_offset",
                        format!("`_offset` must be a whole number from 0 to {MAX_OFFSET}"),
                    )),
                },
                ("_sort", Some(text)) => match parse_sort(text, resource, readable) {
                    Ok(sort) => list.sort = Some(sort),
                    Err(error) => errors.push(error),
                },
                _ => {
                    if list.filters.len() >= MAX_FILTERS {
                        if !std::mem::replace(&mut too_many, true) {
                            errors.push(ApiError::invalid_query_param(
                                &key,
                                format!("a list accepts at most {MAX_FILTERS} filters"),
                            ));
                        }
                        continue;
                    }

                    match parse_filter(&key, &value, resource, readable) {
                        Ok(filter) => list.filters.push(filter),
                        Err(error) => errors.push(error),
                    }
                }
            }
        }

        list.fields = projection(fields.as_deref(), resource, readable, &mut errors);

        ApiErrors::check(errors).map(|()| list)
    }
}

fn parse_sort(raw: &str, resource: &ResourceDef, readable: &[String]) -> Result<Sort, ApiError> {
    let (descending, name) = match raw.strip_prefix('-') {
        Some(name) => (true, name),
        None => (false, raw),
    };

    if let Some(column) = SystemColumn::parse(name) {
        return Ok(Sort {
            column: Column::System(column),
            descending,
        });
    }

    let field = readable_field(name, "_sort", resource, readable)?;

    if field.sensitive {
        return Err(ApiError::field_not_sortable(
            "_sort",
            format!("field `{name}` is sensitive and cannot be sorted"),
        ));
    }

    if !field.sortable {
        return Err(ApiError::field_not_sortable(
            "_sort",
            format!("field `{name}` is not sortable"),
        ));
    }

    Ok(Sort {
        column: Column::Field(Arc::clone(field)),
        descending,
    })
}

fn readable_field<'a>(
    name: &str,
    parameter: &str,
    resource: &'a ResourceDef,
    readable: &[String],
) -> Result<&'a Arc<FieldDef>, ApiError> {
    match resource.field(name) {
        Some(field) if readable.iter().any(|allowed| allowed == name) => Ok(field),
        _ => Err(not_readable(parameter, name, readable)),
    }
}

fn parse_filter(key: &str, raw: &Param, resource: &ResourceDef, readable: &[String]) -> Result<ClientFilter, ApiError> {
    let (name, op) = match key.rsplit_once("__") {
        Some((name, op)) => match Op::parse(op) {
            Some(op) => (name, op),
            None if resource.field(name).is_some() || SystemColumn::parse(name).is_some() => {
                return Err(ApiError::invalid_query_param(
                    key,
                    format!(
                        "unknown operator `{op}`; use eq, neq, gt, gte, lt, lte, in, nin, is_null, is_not_null, like, ilike, contains, starts_with or ends_with"
                    ),
                ));
            }
            None => (key, Op::Eq),
        },
        None => (key, Op::Eq),
    };

    let column = match SystemColumn::parse(name) {
        Some(column) => Column::System(column),
        None => Column::Field(Arc::clone(readable_field(name, key, resource, readable)?)),
    };

    if let Column::Field(field) = &column
        && field.sensitive
        && !matches!(op, Op::IsNull | Op::IsNotNull)
    {
        return Err(ApiError::invalid_query_param(
            key,
            format!(
                "field `{}` is sensitive and cannot be filtered except with is_null or is_not_null",
                field.name
            ),
        ));
    }

    check_operator(&column, op, key)?;

    let operand = match op {
        Op::IsNull | Op::IsNotNull => match raw.text() {
            Some("true" | "1") => Operand::None,
            _ => {
                return Err(ApiError::invalid_query_param(
                    key,
                    format!("`{key}` takes `true` or `1`; use the other operator to negate"),
                ));
            }
        },
        Op::In | Op::Nin => {
            let (values, separated) = match raw {
                Param::Text(text) => (
                    text.split(',')
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .collect::<Vec<_>>(),
                    " comma-separated",
                ),
                Param::List(values) => (values.iter().map(String::as_str).collect(), ""),
            };

            if values.is_empty() || values.len() > MAX_LIST_VALUES {
                return Err(ApiError::invalid_query_param(
                    key,
                    format!("`{key}` takes 1 to {MAX_LIST_VALUES}{separated} values"),
                ));
            }

            Operand::Many(
                values
                    .into_iter()
                    .map(|value| parse_value(&column, op, value, key))
                    .collect::<Result<_, _>>()?,
            )
        }
        _ => {
            let Some(raw) = raw.text() else {
                return Err(ApiError::invalid_query_param(
                    key,
                    format!("`{key}` takes a single value; use `{name}__in` to match any of a list"),
                ));
            };

            Operand::One(parse_value(&column, op, raw, key)?)
        }
    };

    Ok(ClientFilter { column, op, operand })
}

/// Whether a list filter may use `op` on `column`. The spec and the parser share this check.
#[must_use]
pub(crate) fn operator_allowed(column: &Column, op: Op) -> bool {
    match column {
        Column::System(_) => !op.is_pattern(),
        Column::Field(field) => {
            if op.is_pattern() && !(field.searchable && field.kind.is_text()) {
                return false;
            }

            let unsupported = match field.kind {
                FieldKind::Json => !matches!(op, Op::IsNull | Op::IsNotNull),
                FieldKind::Boolean => op.is_ordering(),
                FieldKind::String
                | FieldKind::Text
                | FieldKind::Number
                | FieldKind::Datetime
                | FieldKind::Timestamp
                | FieldKind::Uuid
                | FieldKind::Enum
                | FieldKind::Relation
                | FieldKind::Other => field.to_many && !matches!(op, Op::IsNull | Op::IsNotNull),
            };

            !unsupported
        }
    }
}

fn check_operator(column: &Column, op: Op, key: &str) -> Result<(), ApiError> {
    if operator_allowed(column, op) {
        return Ok(());
    }

    match column {
        Column::System(_) => Err(ApiError::invalid_query_param(
            key,
            format!("`{}` does not support text search", column.name()),
        )),
        Column::Field(field) if op.is_pattern() && !(field.searchable && field.kind.is_text()) => {
            Err(ApiError::field_not_searchable(
                key,
                format!("field `{}` must be a searchable text field to use `{key}`", field.name),
            ))
        }
        Column::Field(field) => Err(ApiError::invalid_query_param(
            key,
            format!("field `{}` does not support this operator", field.name),
        )),
    }
}

fn parse_value(column: &Column, op: Op, raw: &str, key: &str) -> Result<Arg, ApiError> {
    let invalid = |reason: String| ApiError::invalid_query_param(key, format!("`{key}`: {reason}"));

    if op.is_pattern() {
        return Ok(Arg::Text(pattern(op, raw)));
    }

    match column {
        Column::System(column) => column.parse_value(raw).map_err(invalid),
        Column::Field(field) => match field.kind {
            kind if kind.is_numeric() => raw
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .map(Arg::Float)
                .ok_or_else(|| invalid(format!("`{raw}` is not a number"))),
            FieldKind::Boolean => match raw {
                "true" | "1" => Ok(Arg::Bool(true)),
                "false" | "0" => Ok(Arg::Bool(false)),
                _ => Err(invalid(format!("`{raw}` is not `true` or `false`"))),
            },
            _ => Ok(Arg::Text(raw.to_string())),
        },
    }
}

/// Readable searchable text fields whose `contains` match is OR'd for console search.
///
/// REST list filters stay AND-only; this helper is not used by `/v1` query parsing.
#[must_use]
fn readable_contains_filters(resource: &ResourceDef, readable: &[String], term: &str) -> Vec<ClientFilter> {
    resource
        .fields
        .iter()
        .filter(|field| field.searchable && field.kind.is_text() && readable.iter().any(|name| name == &field.name))
        .map(|field| ClientFilter {
            column: Column::Field(Arc::clone(field)),
            op: Op::Contains,
            operand: Operand::One(Arg::Text(pattern(Op::Contains, term))),
        })
        .collect()
}

/// `contains`, `starts_with` and `ends_with` match the text literally; `like` and `ilike` keep
/// the caller's wildcards.
fn pattern(op: Op, raw: &str) -> String {
    let escaped = || raw.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");

    match op {
        Op::Contains => format!("%{}%", escaped()),
        Op::StartsWith => format!("{}%", escaped()),
        Op::EndsWith => format!("%{}", escaped()),
        _ => raw.to_string(),
    }
}
