//! Query-string parsing for the dynamic resource list/show endpoints
//! (`_limit`, `_offset`, `_sort`, `fields`, `filter__op`, `include`) into a
//! `ListOptions` the GET handler hands to the DB layer.
//!
//! Validation is field-aware: every referenced name must be in the caller's
//! permitted read set (`ResourceContext.allowed_fields`), `_sort` requires
//! `sortable: true`, `like`/`ilike` require `searchable: true`, and values
//! are coerced against each field's declared type. Errors are aggregated so
//! the client sees the full picture rather than the first failure.

use std::collections::HashMap;

use db::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
    ResourceField, escape_like_pattern, validate_like_pattern,
};
use serde_json::Value;
use validation::ParamError;

use crate::context::ResourceContext;
use crate::http::include_query::{self, IncludeTree};

const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 1000;
/// Deep offsets are almost always a caller bug (or abuse) rather than real
/// paging, and each one costs Postgres a full scan-and-discard of the rows
/// ahead of it; reject rather than silently clamp so the caller notices.
const MAX_OFFSET: i64 = 100_000;

#[derive(Debug, Clone)]
pub(crate) struct ListOptions {
    pub(crate) filters: Vec<DbFilter>,
    pub(crate) sort: Option<DbSort>,
    /// `None` means "no projection; use the role-allowed fields as-is."
    pub(crate) select: Option<Vec<String>>,
    pub(crate) limit: i64,
    pub(crate) offset: i64,
    /// JSON:API include tree. Empty when no `?include=` was passed.
    pub(crate) include: IncludeTree,
}

impl ListOptions {
    pub(crate) fn to_db(&self) -> DbListQuery {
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
pub(crate) fn parse(
    raw: &HashMap<String, String>,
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
            "INVALID_QUERY_PARAM",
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
            "LIMIT_OUT_OF_RANGE",
            format!("_limit must be at least 1 (got {value})"),
        ),
        Err(_) => state.push_err(
            key,
            "INVALID_VALUE",
            format!("_limit must be an integer (got {value:?})"),
        ),
    }
}

fn parse_offset(state: &mut ParseState, key: &str, value: &str) {
    match value.parse::<i64>() {
        Ok(n) if (0..=MAX_OFFSET).contains(&n) => state.offset = n,
        Ok(n) if n > MAX_OFFSET => state.push_err(
            key,
            "OFFSET_OUT_OF_RANGE",
            format!("_offset must be at most {MAX_OFFSET} (got {value})"),
        ),
        _ => state.push_err(
            key,
            "INVALID_VALUE",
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
        state.push_err(key, "INVALID_VALUE", "_sort must name a field".to_owned());
        return;
    }
    match allowed.get(name) {
        None => state.push_err(
            key,
            "UNKNOWN_FIELD",
            format!("field {name:?} is not a readable attribute of {resource:?}"),
        ),
        Some(field) if !field.sortable => state.push_err(
            key,
            "FIELD_NOT_SORTABLE",
            format!("field {name:?} is not sortable"),
        ),
        Some(field) => {
            state.sort = Some(DbSort {
                field: field.name.clone(),
                kind: kind_of(&field.field_type),
                direction,
            });
        }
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
        if allowed.contains_key(name) {
            names.push(name.to_owned());
        } else {
            state.push_err(
                key,
                "UNKNOWN_FIELD",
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
    let Some(field) = allowed.get(field_name) else {
        state.push_err(
            key,
            "UNKNOWN_FIELD",
            format!("field {field_name:?} is not a readable attribute of {resource:?}"),
        );
        return;
    };
    let Some(op) = parse_op(op_str) else {
        state.push_err(
            key,
            "UNKNOWN_OPERATOR",
            format!(
                "operator {op_str:?} is not supported; valid: \
                eq, neq, gt, gte, lt, lte, in, nin, is_null, is_not_null, \
                like, ilike, contains, starts_with, ends_with"
            ),
        );
        return;
    };
    if is_text_search_op(op) && !field.searchable {
        state.push_err(
            key,
            "FIELD_NOT_SEARCHABLE",
            format!(
                "field {field_name:?} does not support text-search operators \
                (like, ilike, contains, starts_with, ends_with) \
                (mark it `searchable: true` in the registry)"
            ),
        );
        return;
    }
    let kind = kind_of(&field.field_type);
    match build_filter_value(op, kind, value) {
        Ok(v) => state.filters.push(DbFilter {
            field: field.name.clone(),
            kind,
            op,
            value: v,
        }),
        Err(detail) => state.push_err(key, "INVALID_VALUE", detail),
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

/// Map a `ResourceField.field_type` string (deserialized from the YAML `type:`)
/// to the SQL cast kind. Unknown types fall back to text — the parser will
/// still produce safe SQL, just without numeric/boolean operators.
fn kind_of(field_type: &str) -> FieldKind {
    match field_type {
        "number" => FieldKind::Number,
        "boolean" => FieldKind::Boolean,
        "datetime" | "timestamp" => FieldKind::Timestamp,
        _ => FieldKind::Text,
    }
}

fn build_filter_value(op: DbFilterOp, kind: FieldKind, raw: &str) -> Result<DbFilterValue, String> {
    match op {
        // Only an affirmative value is accepted: the SQL emitted for `is_null`
        // is driven by `filter.op` alone (see `db::query::push_filter`), so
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
        FieldKind::Text | FieldKind::Timestamp => Ok(DbFilterValue::Text(raw.to_owned())),
        FieldKind::Number => raw
            .parse::<f64>()
            .map(DbFilterValue::Number)
            .map_err(|_| format!("expected a number, got {raw:?}")),
        FieldKind::Boolean => match raw {
            "true" | "1" => Ok(DbFilterValue::Bool(true)),
            "false" | "0" => Ok(DbFilterValue::Bool(false)),
            _ => Err(format!("expected true|false, got {raw:?}")),
        },
    }
}

fn parse_list(kind: FieldKind, raw: &str) -> Result<DbFilterValue, String> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| format!("in/nin value must be a JSON array, got {raw:?}"))?;
    let Value::Array(items) = parsed else {
        return Err(format!("in/nin value must be a JSON array, got {raw:?}"));
    };
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for (i, v) in items.into_iter().enumerate() {
        let s = match (kind, &v) {
            (_, Value::String(s)) => s.clone(),
            (FieldKind::Number | FieldKind::Text | FieldKind::Timestamp, Value::Number(n)) => {
                n.to_string()
            }
            (FieldKind::Boolean, Value::Bool(b)) => b.to_string(),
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

    use db::{DbFilterOp, ResourceRow};

    use super::{HashMap, MAX_LIMIT, MAX_OFFSET, ResourceContext, ResourceField, parse};
    use crate::context::Action;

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
            filters: None,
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
        assert_eq!(errs[0].code, "UNKNOWN_FIELD");
        assert_eq!(errs[0].parameter, "fields");
        assert!(
            errs[0].detail.contains("ssn"),
            "detail should name the field: {}",
            errs[0].detail
        );
    }

    #[test]
    fn sort_on_non_sortable_field_returns_error() {
        // `address` is `sortable: false` in examples/homes.yaml.
        let context = ctx(vec![field("address", "string", false, true)]);
        let raw = raw_params(&[("_sort", "address")]);

        let errs =
            parse(&raw, &context).expect_err("sorting a non-sortable field must be rejected");
        assert_eq!(errs[0].code, "FIELD_NOT_SORTABLE");
        assert_eq!(errs[0].parameter, "_sort");
    }

    #[test]
    fn sort_on_unknown_field_returns_error() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_sort", "nope")]);

        let errs = parse(&raw, &context).expect_err("sorting an unknown field must be rejected");
        assert_eq!(errs[0].code, "UNKNOWN_FIELD");
        assert_eq!(errs[0].parameter, "_sort");
    }

    #[test]
    fn filter_contains_on_non_searchable_field_returns_error() {
        // `status` is `searchable: false` in examples/homes.yaml.
        let context = ctx(vec![field("status", "enum", true, false)]);
        let raw = raw_params(&[("status__contains", "active")]);

        let errs = parse(&raw, &context)
            .expect_err("text-search op on a non-searchable field must be rejected");
        assert_eq!(errs[0].code, "FIELD_NOT_SEARCHABLE");
        assert_eq!(errs[0].parameter, "status__contains");
    }

    #[test]
    fn filter_ilike_on_non_searchable_field_returns_error() {
        let context = ctx(vec![field("status", "enum", true, false)]);
        let raw = raw_params(&[("status__ilike", "%a%")]);

        let errs = parse(&raw, &context)
            .expect_err("text-search op on a non-searchable field must be rejected");
        assert_eq!(errs[0].code, "FIELD_NOT_SEARCHABLE");
        assert_eq!(errs[0].parameter, "status__ilike");
    }

    #[test]
    fn filter_unknown_operator_returns_error() {
        let context = ctx(vec![field("price", "number", true, false)]);
        let raw = raw_params(&[("price__zzz", "1")]);

        let errs = parse(&raw, &context).expect_err("unknown filter operator must be rejected");
        assert_eq!(errs[0].code, "UNKNOWN_OPERATOR");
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
        assert_eq!(errs[0].code, "INVALID_VALUE");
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
        assert_eq!(errs[0].code, "OFFSET_OUT_OF_RANGE");
        assert_eq!(errs[0].parameter, "_offset");
    }

    #[test]
    fn rejects_negative_offset() {
        let context = ctx(vec![]);
        let raw = raw_params(&[("_offset", "-1")]);

        let errs = parse(&raw, &context).expect_err("negative offset must be rejected");
        assert_eq!(errs[0].code, "INVALID_VALUE");
        assert_eq!(errs[0].parameter, "_offset");
    }

    #[test]
    fn filter_like_pattern_over_max_length_is_rejected() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw_pattern = "a".repeat(201);
        let raw = raw_params(&[("title__like", &raw_pattern)]);

        let errs = parse(&raw, &context).expect_err("overlong like pattern must be rejected");
        assert_eq!(errs[0].code, "INVALID_VALUE");
        assert_eq!(errs[0].parameter, "title__like");
    }

    #[test]
    fn filter_ilike_wildcard_dense_pattern_is_rejected() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw_pattern = "%".repeat(11);
        let raw = raw_params(&[("title__ilike", &raw_pattern)]);

        let errs =
            parse(&raw, &context).expect_err("wildcard-dense ilike pattern must be rejected");
        assert_eq!(errs[0].code, "INVALID_VALUE");
        assert_eq!(errs[0].parameter, "title__ilike");
    }

    #[test]
    fn filter_like_reasonable_pattern_is_accepted() {
        let context = ctx(vec![field("title", "string", true, true)]);
        let raw = raw_params(&[("title__like", "%foo%")]);

        let opts = parse(&raw, &context).expect("reasonable like pattern must be accepted");
        assert_eq!(opts.filters.len(), 1);
        assert_eq!(opts.filters[0].op, DbFilterOp::Like);
    }
}
