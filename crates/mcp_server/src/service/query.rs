//! Filter-value coercion and query assembly: turns a [`super::dto::FilterParam`]/
//! [`super::dto::SortParam`] list plus paging arguments into the port's
//! [`db::DbListQuery`]. The MCP-surface analogue of the HTTP query grammar's
//! `build_filter_value` in `crates/server/src/http/list_query.rs`.

use db::{
    DbDirection, DbFilter, DbFilterOp, DbFilterValue, DbListQuery, DbSort, FieldKind,
    escape_like_pattern, validate_like_pattern,
};
use serde_json::Value;

use super::dto::{FilterOp, FilterParam, SortDirection, SortParam, ValueKind};

/// Rows returned when the caller doesn't ask for a `limit`.
const DEFAULT_LIMIT: i64 = 100;
/// Ceiling on `limit`. Larger requests clamp rather than fail.
const MAX_LIMIT: i64 = 1000;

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
    /// The `Err` string is user-facing: it goes straight back to the model as
    /// an `invalid_params` message.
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

    /// Explicit `kind` wins; otherwise infers from the JSON type of `value`
    /// (arrays probe their first item). `timestamp` is only reachable by
    /// asking for it explicitly.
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
pub(crate) fn build_query(
    filters: Vec<FilterParam>,
    sort: Option<SortParam>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<DbListQuery, String> {
    // Above the cap clamps rather than erroring; below one is a bug.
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
        FilterOp::Like | FilterOp::Ilike => {
            let raw = text_value(value, field)?;
            validate_like_pattern(&raw)?;
            Ok(DbFilterValue::Text(raw))
        }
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

/// The list side of `in`/`nin`; the port casts the resulting `text[]` to the
/// element type implied by the filter's kind.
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

/// Render a JSON scalar as text; containers are rejected rather than stringified.
fn scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use db::{DbFilterOp, DbFilterValue};
    use serde_json::{Value, json};

    use super::{FieldKind, FilterOp, FilterParam, ValueKind, build_query};

    /// `FilterOp` isn't a re-export of [`db::DbFilterOp`], so nothing forces
    /// its wire vocabulary to track the canonical one — this walks every
    /// variant and checks its wire name against what it maps to.
    #[test]
    fn filter_op_wire_names_match_the_canonical_db_filter_op_vocabulary() {
        let all_ops = [
            FilterOp::Eq,
            FilterOp::Neq,
            FilterOp::Gt,
            FilterOp::Gte,
            FilterOp::Lt,
            FilterOp::Lte,
            FilterOp::In,
            FilterOp::Nin,
            FilterOp::IsNull,
            FilterOp::IsNotNull,
            FilterOp::Like,
            FilterOp::Ilike,
            FilterOp::Contains,
            FilterOp::StartsWith,
            FilterOp::EndsWith,
        ];

        let mut wire_names: Vec<String> = Vec::with_capacity(all_ops.len());
        for op in all_ops {
            let json = serde_json::to_string(&op).unwrap();
            let wire_name = json.trim_matches('"').to_owned();
            let db_op: DbFilterOp = op.into();
            assert_eq!(
                db_op.as_str(),
                wire_name,
                "FilterOp::{op:?} serializes as {wire_name:?} but maps to \
                 DbFilterOp::{db_op:?} (\"{}\")",
                db_op.as_str()
            );
            wire_names.push(wire_name);
        }

        wire_names.sort_unstable();
        let mut expected: Vec<&str> = DbFilterOp::ALL.to_vec();
        expected.sort_unstable();
        assert_eq!(wire_names, expected);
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
    fn like_pattern_over_max_length_is_rejected() {
        let raw_pattern = "a".repeat(db::MAX_LIKE_PATTERN_LEN + 1);
        assert!(
            filter("title", FilterOp::Like, Some(json!(raw_pattern)))
                .into_db()
                .is_err()
        );
    }

    #[test]
    fn ilike_wildcard_dense_pattern_is_rejected() {
        let raw_pattern = "%".repeat(db::MAX_LIKE_WILDCARDS + 1);
        assert!(
            filter("title", FilterOp::Ilike, Some(json!(raw_pattern)))
                .into_db()
                .is_err()
        );
    }

    #[test]
    fn reasonable_like_pattern_is_accepted() {
        let f = filter("title", FilterOp::Like, Some(json!("%foo%")))
            .into_db()
            .unwrap();
        assert!(matches!(f.value, DbFilterValue::Text(p) if p == "%foo%"));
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
