//! Query-string parsing for the dynamic resource list/show endpoints
//! (`_limit`, `_offset`, `_sort`, `fields`, `filter__op`, `include`) into a
//! `ListOptions` the GET handler hands to the DB layer.
//!
//! Validation is field-aware: every referenced name must be in the caller's
//! permitted read set (`ResourceContext.allowed_fields`), `_sort` requires
//! `sortable: true`, the pattern operators require `searchable: true` on a
//! field that compares as text, and values are coerced against each field's
//! declared type. Errors are aggregated so the client sees the full picture
//! rather than the first failure.

use std::collections::HashMap;
use std::hash::BuildHasher;

use serde_json::Value;

use crate::db::{
    Cardinality, DbColumn, DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery,
    DbRelationMembership, DbSort, FieldKind, ResourceField, escape_like_pattern,
    is_timestamp_literal, junction_source_key, junction_table_name, junction_target_key,
    validate_like_pattern,
};
use crate::types::FieldType;
use crate::v1::context::ResourceContext;
use crate::v1::include_query::{self, IncludeTree};
use crate::validation::{ParamError, codes};

const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 1000;
/// Deep offsets are almost always a caller bug (or abuse) rather than real
/// paging, and each one costs Postgres a full scan-and-discard of the rows
/// ahead of it; reject rather than silently clamp so the caller notices.
const MAX_OFFSET: i64 = 100_000;

#[derive(Debug, Clone)]
pub struct ListOptions {
    pub filters: Vec<DbFilter>,
    pub sort: Option<DbSort>,
    /// `None` means "no projection; use the role-allowed fields as-is."
    pub select: Option<Vec<String>>,
    pub limit: i64,
    pub offset: i64,
    /// JSON:API include tree. Empty when no `?include=` was passed.
    pub include: IncludeTree,
}

impl ListOptions {
    /// A page of records with no filters, sort, field projection, or includes.
    #[must_use]
    pub const fn page(limit: i64, offset: i64) -> Self {
        Self {
            filters: Vec::new(),
            sort: None,
            select: None,
            limit,
            offset,
            include: IncludeTree::new(),
        }
    }

    pub fn to_db(&self) -> DbListQuery {
        DbListQuery {
            filters: self.filters.clone(),
            sort: self.sort.clone(),
            limit: self.limit,
            offset: self.offset,
        }
    }
}

/// Parse the raw query map. Returns `Err(errors)` when any param fails
/// validation; in that case the handler renders a 400 JSON:API document.
pub fn parse<S: BuildHasher>(
    raw: &HashMap<String, String, S>,
    ctx: &ResourceContext,
) -> Result<ListOptions, Vec<ParamError>> {
    let mut state = ParseState::new();
    let allowed: HashMap<&str, &ResourceField> = ctx
        .allowed_fields
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    let resource = ctx.resource.name.as_str();

    // Deterministic order for tests and humans reading errors.
    let mut entries: Vec<(&String, &String)> = raw.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));

    for (key, value) in entries {
        dispatch(&mut state, key, value, &allowed, resource);
    }

    state.finish()
}

struct ParseState {
    errors: Vec<ParamError>,
    filters: Vec<DbFilter>,
    sort: Option<DbSort>,
    select: Option<Vec<String>>,
    limit: i64,
    offset: i64,
    include: IncludeTree,
}

impl ParseState {
    const fn new() -> Self {
        Self {
            errors: Vec::new(),
            filters: Vec::new(),
            sort: None,
            select: None,
            limit: DEFAULT_LIMIT,
            offset: 0,
            include: IncludeTree::new(),
        }
    }

    fn push_err(&mut self, parameter: &str, code: &'static str, detail: String) {
        self.errors.push(ParamError {
            parameter: parameter.to_owned(),
            code,
            detail,
        });
    }

    fn finish(self) -> Result<ListOptions, Vec<ParamError>> {
        if self.errors.is_empty() {
            Ok(ListOptions {
                filters: self.filters,
                sort: self.sort,
                select: self.select,
                limit: self.limit,
                offset: self.offset,
                include: self.include,
            })
        } else {
            Err(self.errors)
        }
    }
}

fn dispatch(
    state: &mut ParseState,
    key: &str,
    value: &str,
    allowed: &HashMap<&str, &ResourceField>,
    resource: &str,
) {
    match key {
        "_limit" => parse_limit(state, key, value),
        "_offset" => parse_offset(state, key, value),
        "_sort" => parse_sort(state, key, value, allowed, resource),
        "fields" => parse_fields(state, key, value, allowed, resource),
        "include" => parse_include(state, value, allowed, resource),
        k if k.contains("__") => parse_filter(state, key, value, allowed, resource),
        _ => state.push_err(
            key,
            codes::INVALID_QUERY_PARAM,
            format!("unknown query parameter {key:?}"),
        ),
    }
}

fn parse_include(
    state: &mut ParseState,
    value: &str,
    allowed: &HashMap<&str, &ResourceField>,
    resource: &str,
) {
    match include_query::parse_include(value, allowed, resource) {
        Ok(tree) => state.include = tree,
        Err(errs) => state.errors.extend(errs),
    }
}

fn parse_limit(state: &mut ParseState, key: &str, value: &str) {
    match value.parse::<i64>() {
        // Above the documented max silently clamps so a caller probing for
        // "give me everything" doesn't 400. Sub-one is an error since asking
        // for zero or fewer records is almost certainly a bug.
        Ok(n) if n >= 1 => state.limit = n.min(MAX_LIMIT),
        Ok(_) => state.push_err(
            key,
            codes::LIMIT_OUT_OF_RANGE,
            format!("_limit must be at least 1 (got {value})"),
        ),
        Err(_) => state.push_err(
            key,
            codes::INVALID_VALUE,
            format!("_limit must be an integer (got {value:?})"),
        ),
    }
}

fn parse_offset(state: &mut ParseState, key: &str, value: &str) {
    match value.parse::<i64>() {
        Ok(n) if (0..=MAX_OFFSET).contains(&n) => state.offset = n,
        Ok(n) if n > MAX_OFFSET => state.push_err(
            key,
            codes::OFFSET_OUT_OF_RANGE,
            format!("_offset must be at most {MAX_OFFSET} (got {value})"),
        ),
        _ => state.push_err(
            key,
            codes::INVALID_VALUE,
            format!("_offset must be a non-negative integer (got {value:?})"),
        ),
    }
}

fn parse_sort(
    state: &mut ParseState,
    key: &str,
    value: &str,
    allowed: &HashMap<&str, &ResourceField>,
    resource: &str,
) {
    let (direction, name) = value
        .strip_prefix('-')
        .map_or((DbDirection::Asc, value), |stripped| {
            (DbDirection::Desc, stripped)
        });
    if name.is_empty() {
        state.push_err(
            key,
            codes::INVALID_VALUE,
            "_sort must name a field".to_owned(),
        );
        return;
    }
    if let Some(column) = DbColumn::parse(name) {
        state.sort = Some(DbSort {
            field: name.to_owned(),
            kind: column.kind(),
            direction,
            column: Some(column),
        });
        return;
    }
    match allowed.get(name) {
        None => state.push_err(
            key,
            codes::UNKNOWN_FIELD,
            format!("field {name:?} is not a readable attribute of {resource:?}"),
        ),
        Some(field) if !field.sortable => state.push_err(
            key,
            codes::FIELD_NOT_SORTABLE,
            format!("field {name:?} is not sortable"),
        ),
        Some(field) => match kind_of(&field.field_type) {
            Some(kind) => {
                state.sort = Some(DbSort {
                    field: field.name.clone(),
                    kind,
                    direction,
                    column: None,
                });
            }
            None => state.push_err(key, codes::UNKNOWN_FIELD_TYPE, unknown_field_type(field)),
        },
    }
}

fn parse_fields(
    state: &mut ParseState,
    key: &str,
    value: &str,
    allowed: &HashMap<&str, &ResourceField>,
    resource: &str,
) {
    let mut names: Vec<String> = Vec::new();
    for raw_name in value.split(',') {
        let name = raw_name.trim();
        if name.is_empty() {
            continue;
        }
        if allowed.contains_key(name) || DbColumn::parse(name).is_some() {
            names.push(name.to_owned());
        } else {
            state.push_err(
                key,
                codes::UNKNOWN_FIELD,
                format!("field {name:?} is not a readable attribute of {resource:?}"),
            );
        }
    }
    if !names.is_empty() {
        state.select = Some(names);
    }
}

fn parse_filter(
    state: &mut ParseState,
    key: &str,
    value: &str,
    allowed: &HashMap<&str, &ResourceField>,
    resource: &str,
) {
    let Some((field_name, op_str)) = key.rsplit_once("__") else {
        return;
    };
    let Some(op) = parse_op(op_str) else {
        state.push_err(
            key,
            codes::UNKNOWN_OPERATOR,
            format!(
                "operator {op_str:?} is not supported; valid: \
                eq, neq, gt, gte, lt, lte, in, nin, is_null, is_not_null, \
                like, ilike, contains, starts_with, ends_with"
            ),
        );
        return;
    };

    if let Some(column) = DbColumn::parse(field_name) {
        if is_text_search_op(op) {
            state.push_err(
                key,
                codes::INVALID_QUERY_PARAM,
                format!(
                    "operator {op_str:?} is not supported on system column {field_name:?}; \
                    compare it with eq, neq, gt, gte, lt, lte, in or nin instead"
                ),
            );
            return;
        }
        let kind = column.kind();
        match build_filter_value(op, kind, value) {
            Ok(v) => state.filters.push(DbFilter {
                field: field_name.to_owned(),
                kind,
                op,
                value: v,
                column: Some(column),
                relation: None,
            }),
            Err(detail) => state.push_err(key, codes::INVALID_VALUE, detail),
        }
        return;
    }

    let Some(field) = allowed.get(field_name) else {
        state.push_err(
            key,
            codes::UNKNOWN_FIELD,
            format!("field {field_name:?} is not a readable attribute of {resource:?}"),
        );
        return;
    };
    if is_text_search_op(op) && !field.searchable {
        state.push_err(
            key,
            codes::FIELD_NOT_SEARCHABLE,
            format!(
                "field {field_name:?} does not support text-search operators \
                (like, ilike, contains, starts_with, ends_with) \
                (mark it `searchable: true` in the registry)"
            ),
        );
        return;
    }
    let Some(kind) = kind_of(&field.field_type) else {
        state.push_err(key, codes::UNKNOWN_FIELD_TYPE, unknown_field_type(field));
        return;
    };
    if is_text_search_op(op) && !matches!(kind, FieldKind::Text) {
        state.push_err(
            key,
            codes::INVALID_QUERY_PARAM,
            format!(
                "operator {op_str:?} matches text patterns, and field {field_name:?} is \
                declared {:?}; compare it with eq, neq, gt, gte, lt, lte, in or nin instead",
                field.field_type
            ),
        );
        return;
    }

    let relation = match relation_membership(resource, field, op) {
        Ok(rel) => rel,
        Err(detail) => {
            state.push_err(key, codes::INVALID_QUERY_PARAM, detail);
            return;
        }
    };

    match build_filter_value(op, kind, value) {
        Ok(v) => state.filters.push(DbFilter {
            field: field.name.clone(),
            kind,
            op,
            value: v,
            column: None,
            relation,
        }),
        Err(detail) => state.push_err(key, codes::INVALID_VALUE, detail),
    }
}

/// Build junction / child membership metadata for virtual to-many relation
/// filters. Local FK relations (`many-to-one` / `one-to-one`) stay on `data`.
fn relation_membership(
    resource: &str,
    field: &ResourceField,
    op: DbFilterOp,
) -> Result<Option<DbRelationMembership>, String> {
    let Some(rel) = field.relation() else {
        return Ok(None);
    };
    let membership_ops_only = is_text_search_op(op)
        || matches!(
            op,
            DbFilterOp::Gt | DbFilterOp::Gte | DbFilterOp::Lt | DbFilterOp::Lte
        );
    match rel.cardinality {
        Cardinality::ManyToMany => {
            if membership_ops_only {
                return Err(format!(
                    "many-to-many field {:?} only supports eq, neq, in, nin, \
                    is_null, and is_not_null",
                    field.name
                ));
            }
            Ok(Some(DbRelationMembership {
                table: junction_table_name(resource, &rel.resource),
                source_key: junction_source_key(resource, &rel.resource),
                target_key: Some(junction_target_key(resource, &rel.resource)),
            }))
        }
        Cardinality::OneToMany => {
            if membership_ops_only {
                return Err(format!(
                    "one-to-many field {:?} only supports eq, neq, in, nin, \
                    is_null, and is_not_null",
                    field.name
                ));
            }
            Ok(Some(DbRelationMembership {
                table: rel.resource,
                source_key: crate::db::inverse_fk_field(resource),
                target_key: None,
            }))
        }
        Cardinality::ManyToOne | Cardinality::OneToOne | Cardinality::Unknown(_) => Ok(None),
    }
}

fn parse_op(s: &str) -> Option<DbFilterOp> {
    Some(match s {
        "eq" => DbFilterOp::Eq,
        "neq" => DbFilterOp::Neq,
        "gt" => DbFilterOp::Gt,
        "gte" => DbFilterOp::Gte,
        "lt" => DbFilterOp::Lt,
        "lte" => DbFilterOp::Lte,
        "in" => DbFilterOp::In,
        "nin" => DbFilterOp::Nin,
        "is_null" => DbFilterOp::IsNull,
        "is_not_null" => DbFilterOp::IsNotNull,
        "like" => DbFilterOp::Like,
        "ilike" => DbFilterOp::ILike,
        "contains" => DbFilterOp::Contains,
        "starts_with" => DbFilterOp::StartsWith,
        "ends_with" => DbFilterOp::EndsWith,
        _ => return None,
    })
}

/// Operators that need `searchable: true` on the field — i.e. any
/// pattern-match against the text representation.
const fn is_text_search_op(op: DbFilterOp) -> bool {
    matches!(
        op,
        DbFilterOp::Like
            | DbFilterOp::ILike
            | DbFilterOp::Contains
            | DbFilterOp::StartsWith
            | DbFilterOp::EndsWith
    )
}

/// Map a `ResourceField.field_type` string (deserialized from the config `type`)
/// to the SQL cast kind. `None` for a type outside the registry vocabulary:
/// comparing it as text would silently order `10` before `9`, so the caller
/// reports it instead of guessing.
fn kind_of(field_type: &str) -> Option<FieldKind> {
    FieldType::parse(field_type)
        .map(FieldType::sql_kind)
        .map(FieldKind::from)
}

/// Error for a field whose declared type this build doesn't know.
fn unknown_field_type(field: &ResourceField) -> String {
    format!(
        "field {:?} declares type {:?}, which this server does not know how to \
        compare; valid: {}",
        field.name,
        field.field_type,
        FieldType::ALL.join(", ")
    )
}

fn build_filter_value(op: DbFilterOp, kind: FieldKind, raw: &str) -> Result<DbFilterValue, String> {
    match op {
        // Only an affirmative value is accepted: the SQL emitted for `is_null`
        // is driven by `filter.op` alone (see `crate::db::query::push_filter`), so
        // `false`/`0` here would silently run as `is_null` instead of negating
        // it — the caller wants `is_not_null` for that.
        DbFilterOp::IsNull | DbFilterOp::IsNotNull => match raw {
            "true" | "1" => Ok(DbFilterValue::None),
            _ => Err(format!(
                "is_null / is_not_null take true|1; to negate, use the other \
                operator instead of passing false (got {raw:?})"
            )),
        },
        DbFilterOp::In | DbFilterOp::Nin => parse_list(kind, raw),
        // `like`/`ilike` are pass-through for backward compatibility — the
        // caller owns the SQL pattern syntax (and the burden of escaping).
        // New code should prefer `contains`/`starts_with`/`ends_with`.
        DbFilterOp::Like | DbFilterOp::ILike => {
            validate_like_pattern(raw)?;
            Ok(DbFilterValue::Text(raw.to_owned()))
        }
        DbFilterOp::Contains => Ok(DbFilterValue::Text(format!(
            "%{}%",
            escape_like_pattern(raw)
        ))),
        DbFilterOp::StartsWith => Ok(DbFilterValue::Text(format!(
            "{}%",
            escape_like_pattern(raw)
        ))),
        DbFilterOp::EndsWith => Ok(DbFilterValue::Text(format!(
            "%{}",
            escape_like_pattern(raw)
        ))),
        DbFilterOp::Eq
        | DbFilterOp::Neq
        | DbFilterOp::Gt
        | DbFilterOp::Gte
        | DbFilterOp::Lt
        | DbFilterOp::Lte => parse_scalar(kind, raw),
    }
}

fn parse_scalar(kind: FieldKind, raw: &str) -> Result<DbFilterValue, String> {
    match kind {
        FieldKind::Text => Ok(DbFilterValue::Text(raw.to_owned())),
        FieldKind::Number => raw
            .parse::<f64>()
            .map(DbFilterValue::Number)
            .map_err(|_| format!("expected a number, got {raw:?}")),
        FieldKind::Boolean => match raw {
            "true" | "1" => Ok(DbFilterValue::Bool(true)),
            "false" | "0" => Ok(DbFilterValue::Bool(false)),
            _ => Err(format!("expected true|false, got {raw:?}")),
        },
        FieldKind::Timestamp => {
            if is_timestamp_literal(raw) {
                Ok(DbFilterValue::Text(raw.to_owned()))
            } else {
                Err(timestamp_expected(raw))
            }
        }
    }
}

fn timestamp_expected(raw: &str) -> String {
    format!("expected a date or timestamp, e.g. 2024-06-01 or 2024-06-01T09:30:00Z, got {raw:?}")
}

fn parse_list(kind: FieldKind, raw: &str) -> Result<DbFilterValue, String> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| format!("in/nin value must be a JSON array, got {raw:?}"))?;
    let Value::Array(items) = parsed else {
        return Err(format!("in/nin value must be a JSON array, got {raw:?}"));
    };
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for (i, v) in items.into_iter().enumerate() {
        // Every item is bound as text and cast to the field's type by the SQL
        // layer, so one that cannot be that type has to be caught here: it would
        // otherwise reach Postgres as a cast error, i.e. a 500 for a bad request.
        let s = match (kind, &v) {
            (FieldKind::Text, Value::String(s)) => s.clone(),
            (FieldKind::Text | FieldKind::Number, Value::Number(n)) => n.to_string(),
            (FieldKind::Number, Value::String(s)) if s.trim().parse::<f64>().is_ok() => s.clone(),
            (FieldKind::Boolean, Value::Bool(b)) => b.to_string(),
            (FieldKind::Boolean, Value::String(s))
                if matches!(s.as_str(), "true" | "false" | "1" | "0") =>
            {
                s.clone()
            }
            (FieldKind::Timestamp, Value::String(s)) if is_timestamp_literal(s) => s.clone(),
            _ => {
                return Err(format!(
                    "in/nin item at index {i} is not compatible with the field type"
                ));
            }
        };
        out.push(s);
    }
    if out.is_empty() {
        return Err("in/nin value must not be empty".to_owned());
    }
    Ok(DbFilterValue::List(out))
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use uuid::Uuid;

    use crate::db::{DbFilterOp, ResourceRow};

    use super::{
        FieldKind, HashMap, MAX_LIMIT, MAX_OFFSET, ResourceContext, ResourceField, codes, parse,
    };
    use crate::v1::context::Action;

    /// Bare `ResourceField` fixture; tests override `sortable`/`searchable`/
    /// `field_type` via struct-update syntax as needed.
    fn field(name: &str, field_type: &str, sortable: bool, searchable: bool) -> ResourceField {
        ResourceField {
            id: Uuid::nil(),
            resource_id: Uuid::nil(),
            field_id: Uuid::nil(),
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            required: false,
            sortable,
            searchable,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn ctx(allowed_fields: Vec<ResourceField>) -> ResourceContext {
        ResourceContext {
            resource: ResourceRow {
                id: Uuid::nil(),
                name: "properties".to_owned(),
                description: None,
                enabled: true,
                read_only: false,
                allow_anonymous_access: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
            action: Action::Read,
            role: "user".to_owned(),
            allowed_fields,
            row_scope: crate::v1::context::RowScope::AllowAll,
            checks: None,
        }
    }

    fn raw_params(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn fields_unknown_field_returns_error() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw = raw_params(&[("fields", "ssn")]);

        let errs = parse(&raw, &context).expect_err("unknown field in fields= must be rejected");
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].code, codes::UNKNOWN_FIELD);
        assert_eq!(errs[0].parameter, "fields");
        assert!(
            errs[0].detail.contains("ssn"),
            "detail should name the field: {}",
            errs[0].detail
        );
    }

    #[test]
    fn sort_on_non_sortable_field_returns_error() {
        // `address` is `sortable: false` in examples/homes.toml.
        let context = ctx(vec![field("address", "string", false, true)]);
        let raw = raw_params(&[("_sort", "address")]);

        let errs =
            parse(&raw, &context).expect_err("sorting a non-sortable field must be rejected");
        assert_eq!(errs[0].code, codes::FIELD_NOT_SORTABLE);
        assert_eq!(errs[0].parameter, "_sort");
    }

    #[test]
    fn sort_on_unknown_field_returns_error() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_sort", "nope")]);

        let errs = parse(&raw, &context).expect_err("sorting an unknown field must be rejected");
        assert_eq!(errs[0].code, codes::UNKNOWN_FIELD);
        assert_eq!(errs[0].parameter, "_sort");
    }

    #[test]
    fn filter_contains_on_non_searchable_field_returns_error() {
        // `status` is `searchable: false` in examples/homes.toml.
        let context = ctx(vec![field("status", "enum", true, false)]);
        let raw = raw_params(&[("status__contains", "active")]);

        let errs = parse(&raw, &context)
            .expect_err("text-search op on a non-searchable field must be rejected");
        assert_eq!(errs[0].code, codes::FIELD_NOT_SEARCHABLE);
        assert_eq!(errs[0].parameter, "status__contains");
    }

    #[test]
    fn filter_ilike_on_non_searchable_field_returns_error() {
        let context = ctx(vec![field("status", "enum", true, false)]);
        let raw = raw_params(&[("status__ilike", "%a%")]);

        let errs = parse(&raw, &context)
            .expect_err("text-search op on a non-searchable field must be rejected");
        assert_eq!(errs[0].code, codes::FIELD_NOT_SEARCHABLE);
        assert_eq!(errs[0].parameter, "status__ilike");
    }

    #[test]
    fn filter_unknown_operator_returns_error() {
        let context = ctx(vec![field("price", "number", true, false)]);
        let raw = raw_params(&[("price__zzz", "1")]);

        let errs = parse(&raw, &context).expect_err("unknown filter operator must be rejected");
        assert_eq!(errs[0].code, codes::UNKNOWN_OPERATOR);
        assert_eq!(errs[0].parameter, "price__zzz");
    }

    #[test]
    fn filter_is_null_true_is_accepted() {
        let context = ctx(vec![field("price", "number", true, false)]);
        let raw = raw_params(&[("price__is_null", "true")]);

        let opts = parse(&raw, &context).expect("is_null=true must be accepted");
        assert_eq!(opts.filters.len(), 1);
        assert_eq!(opts.filters[0].op, DbFilterOp::IsNull);
    }

    #[test]
    fn filter_is_null_1_is_accepted() {
        let context = ctx(vec![field("price", "number", true, false)]);
        let raw = raw_params(&[("price__is_null", "1")]);

        let opts = parse(&raw, &context).expect("is_null=1 must be accepted");
        assert_eq!(opts.filters.len(), 1);
        assert_eq!(opts.filters[0].op, DbFilterOp::IsNull);
    }

    #[test]
    fn filter_is_null_false_is_rejected() {
        let context = ctx(vec![field("price", "number", true, false)]);
        let raw = raw_params(&[("price__is_null", "false")]);

        // `false` must not silently run as `is_null`; the SQL is driven by the
        // operator alone, so this value can only mislead.
        let errs = parse(&raw, &context).expect_err("is_null=false must be rejected");
        assert_eq!(errs[0].code, codes::INVALID_VALUE);
        assert_eq!(errs[0].parameter, "price__is_null");
    }

    #[test]
    fn limit_above_max_clamps_silently() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_limit", "5000")]);

        let opts = parse(&raw, &context).expect("above-max limit must clamp, not error");
        assert_eq!(opts.limit, MAX_LIMIT);
    }

    #[test]
    fn offset_at_max_is_accepted() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_offset", &MAX_OFFSET.to_string())]);

        let opts = parse(&raw, &context).expect("offset at the max must be accepted");
        assert_eq!(opts.offset, MAX_OFFSET);
    }

    #[test]
    fn rejects_offset_above_max() {
        let context = ctx(vec![]);
        let above = (MAX_OFFSET + 1).to_string();
        let raw = raw_params(&[("_offset", &above)]);

        let errs = parse(&raw, &context).expect_err("offset above the max must be rejected");
        assert_eq!(errs[0].code, codes::OFFSET_OUT_OF_RANGE);
        assert_eq!(errs[0].parameter, "_offset");
    }

    #[test]
    fn rejects_negative_offset() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_offset", "-1")]);

        let errs = parse(&raw, &context).expect_err("negative offset must be rejected");
        assert_eq!(errs[0].code, codes::INVALID_VALUE);
        assert_eq!(errs[0].parameter, "_offset");
    }

    #[test]
    fn filter_like_pattern_over_max_length_is_rejected() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw_pattern = "a".repeat(201);
        let raw = raw_params(&[("title__like", &raw_pattern)]);

        let errs = parse(&raw, &context).expect_err("overlong like pattern must be rejected");
        assert_eq!(errs[0].code, codes::INVALID_VALUE);
        assert_eq!(errs[0].parameter, "title__like");
    }

    #[test]
    fn filter_ilike_wildcard_dense_pattern_is_rejected() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw_pattern = "%".repeat(11);
        let raw = raw_params(&[("title__ilike", &raw_pattern)]);

        let errs =
            parse(&raw, &context).expect_err("wildcard-dense ilike pattern must be rejected");
        assert_eq!(errs[0].code, codes::INVALID_VALUE);
        assert_eq!(errs[0].parameter, "title__ilike");
    }

    #[test]
    fn a_number_field_filter_binds_a_numeric_value() {
        let context = ctx(vec![field("level", "number", true, false)]);
        let raw = raw_params(&[("level__gte", "10")]);

        let opts = parse(&raw, &context).expect("numeric filter must be accepted");
        assert_eq!(opts.filters[0].kind, FieldKind::Number);
        assert!(matches!(
            opts.filters[0].value,
            crate::db::DbFilterValue::Number(n) if (n - 10.0).abs() < f64::EPSILON
        ));
    }

    #[test]
    fn a_boolean_field_sort_is_typed_as_boolean() {
        let context = ctx(vec![field("active", "boolean", true, false)]);
        let raw = raw_params(&[("_sort", "-active")]);

        let opts = parse(&raw, &context).expect("boolean sort must be accepted");
        let sort = opts.sort.expect("sort parsed");
        assert_eq!(sort.kind, FieldKind::Boolean);
    }

    #[test]
    fn a_filter_on_a_field_with_an_unknown_declared_type_is_rejected() {
        let context = ctx(vec![field("weird", "spaceship", true, false)]);
        let raw = raw_params(&[("weird__eq", "1")]);

        let errs = parse(&raw, &context).expect_err("an unknown declared type must be reported");
        assert_eq!(errs[0].code, codes::UNKNOWN_FIELD_TYPE);
        assert_eq!(errs[0].parameter, "weird__eq");
    }

    #[test]
    fn a_sort_on_a_field_with_an_unknown_declared_type_is_rejected() {
        let context = ctx(vec![field("weird", "spaceship", true, false)]);
        let raw = raw_params(&[("_sort", "weird")]);

        let errs = parse(&raw, &context).expect_err("an unknown declared type must be reported");
        assert_eq!(errs[0].code, codes::UNKNOWN_FIELD_TYPE);
        assert_eq!(errs[0].parameter, "_sort");
    }

    /// `ILIKE` against the numeric accessor is the shape of a 500, so the
    /// grammar has to refuse it even where the field is marked searchable.
    #[test]
    fn filter_contains_on_a_searchable_number_field_returns_error() {
        let context = ctx(vec![field("price", "number", true, true)]);
        let raw = raw_params(&[("price__contains", "10")]);

        let errs = parse(&raw, &context)
            .expect_err("a pattern operator on a number field must be rejected");
        assert_eq!(errs[0].code, codes::INVALID_QUERY_PARAM);
        assert_eq!(errs[0].parameter, "price__contains");
        assert!(
            errs[0].detail.contains("contains") && errs[0].detail.contains("number"),
            "detail names the operator and the field type: {}",
            errs[0].detail
        );
    }

    #[test]
    fn filter_ilike_on_a_searchable_datetime_field_returns_error() {
        let context = ctx(vec![field("listed_at", "datetime", true, true)]);
        let raw = raw_params(&[("listed_at__ilike", "2024%")]);

        let errs = parse(&raw, &context)
            .expect_err("a pattern operator on a datetime field must be rejected");
        assert_eq!(errs[0].code, codes::INVALID_QUERY_PARAM);
        assert_eq!(errs[0].parameter, "listed_at__ilike");
    }

    /// Every type that compares as text takes the pattern operators, not just
    /// `string` and `text`.
    #[test]
    fn filter_contains_on_a_searchable_enum_field_is_accepted() {
        let context = ctx(vec![field("status", "enum", true, true)]);
        let raw = raw_params(&[("status__contains", "activ")]);

        let opts = parse(&raw, &context).expect("a text-kind field takes pattern operators");
        assert_eq!(opts.filters[0].op, DbFilterOp::Contains);
        assert_eq!(opts.filters[0].kind, FieldKind::Text);
    }

    #[test]
    fn filter_like_reasonable_pattern_is_accepted() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw = raw_params(&[("title__like", "%foo%")]);

        let opts = parse(&raw, &context).expect("reasonable like pattern must be accepted");
        assert_eq!(opts.filters.len(), 1);
        assert_eq!(opts.filters[0].op, DbFilterOp::Like);
    }

    #[test]
    fn system_created_at_is_sortable_without_a_binding() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_sort", "-created_at")]);
        let opts = parse(&raw, &context).expect("created_at is always sortable");
        let sort = opts.sort.expect("sort set");
        assert_eq!(sort.field, "created_at");
        assert_eq!(sort.column, Some(crate::db::DbColumn::CreatedAt));
        assert_eq!(sort.direction, crate::db::DbDirection::Desc);
    }

    #[test]
    fn system_updated_at_is_projectable_via_fields() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw = raw_params(&[("fields", "title,updated_at")]);
        let opts = parse(&raw, &context).expect("updated_at is projectable");
        assert_eq!(
            opts.select.as_deref(),
            Some(["title".to_owned(), "updated_at".to_owned()].as_slice())
        );
    }

    #[test]
    fn system_created_at_filter_targets_the_row_column() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("created_at__gte", "2024-01-01T00:00:00Z")]);
        let opts = parse(&raw, &context).expect("created_at filters");
        assert_eq!(opts.filters.len(), 1);
        assert_eq!(opts.filters[0].column, Some(crate::db::DbColumn::CreatedAt));
    }

    fn items_ctx(allowed_fields: Vec<ResourceField>) -> ResourceContext {
        ResourceContext {
            resource: ResourceRow {
                id: Uuid::nil(),
                name: "items".to_owned(),
                description: None,
                enabled: true,
                read_only: false,
                allow_anonymous_access: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
            action: Action::Read,
            role: "user".to_owned(),
            allowed_fields,
            row_scope: crate::v1::context::RowScope::AllowAll,
            checks: None,
        }
    }

    #[test]
    fn many_to_many_tags_eq_builds_junction_membership() {
        use serde_json::json;
        let mut tags = field("tags", "relation", false, false);
        tags.relations = Some(json!({
            "resource": "tags",
            "type": "many-to-many",
            "field": "id",
            "name": "tags"
        }));
        let context = items_ctx(vec![tags]);
        let tag_id = "11111111-1111-1111-1111-111111111111";
        let raw = raw_params(&[("tags__eq", tag_id)]);
        let opts = parse(&raw, &context).expect("m2m eq");
        let filter = &opts.filters[0];
        let rel = filter.relation.as_ref().expect("junction membership");
        assert_eq!(rel.table, "rel_items__tags");
        assert_eq!(rel.source_key, "items_id");
        assert_eq!(rel.target_key.as_deref(), Some("tags_id"));
        assert_eq!(filter.op, DbFilterOp::Eq);
    }

    #[test]
    fn many_to_many_tags_in_builds_junction_membership() {
        use serde_json::json;
        let mut tags = field("tags", "relation", false, false);
        tags.relations = Some(json!({
            "resource": "tags",
            "type": "many-to-many",
            "field": "id"
        }));
        let context = items_ctx(vec![tags]);
        let raw = raw_params(&[(
            "tags__in",
            r#"["11111111-1111-1111-1111-111111111111","22222222-2222-2222-2222-222222222222"]"#,
        )]);
        let opts = parse(&raw, &context).expect("m2m in");
        assert_eq!(opts.filters[0].op, DbFilterOp::In);
        assert!(opts.filters[0].relation.is_some());
    }
}
