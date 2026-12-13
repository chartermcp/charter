use serde_json::Value;

use super::resolve::Claims;
use super::types::{CompareOp, Expected, Filter};

/// Outcome of converting permission filters into SQL predicates.
#[derive(Clone, Debug, PartialEq)]
pub enum SqlFilter {
    /// No filters (or empty list) — do not restrict the query.
    AllowAll,
    /// Malformed/unusable filter or unresolved claim — match no rows.
    MatchNone,
    /// Parameterized WHERE fragment (without leading WHERE).
    Clause { sql: String, binds: Vec<Value> },
}

/// Outcome of evaluating filters against an in-memory row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMatch {
    Allow,
    Deny,
}

const SYSTEM_COLUMNS: &[&str] = &["id", "created_at", "updated_at"];

/// Build a SQL WHERE clause for dynamic resource tables.
///
/// System columns (`id`, `created_at`, `updated_at`) are compared as columns.
/// Other fields use `(data->>'field')`. `refTable` becomes a subquery excluding soft-deleted related rows.
#[must_use]
pub fn filters_to_sql(filters: &[Filter], claims: &Claims) -> SqlFilter {
    if filters.is_empty() {
        return SqlFilter::AllowAll;
    }

    match compile_and(filters, claims) {
        Ok(None) => SqlFilter::AllowAll,
        Ok(Some(clause)) => SqlFilter::Clause {
            sql: clause.sql,
            binds: clause.binds,
        },
        Err(()) => SqlFilter::MatchNone,
    }
}

/// Evaluate whether an in-memory row satisfies permission filters.
///
/// `row` should include system columns at the top level and resource attributes
/// either flattened or nested under `data`.
#[must_use]
pub fn row_matches(filters: &[Filter], row: &Value, claims: &Claims) -> FilterMatch {
    if filters.is_empty() {
        return FilterMatch::Allow;
    }

    if filters.iter().all(|filter| match_filter(filter, row, claims)) {
        FilterMatch::Allow
    } else {
        FilterMatch::Deny
    }
}

#[derive(Clone, Debug)]
struct Compiled {
    sql: String,
    binds: Vec<Value>,
}

fn compile_and(filters: &[Filter], claims: &Claims) -> Result<Option<Compiled>, ()> {
    let mut parts = Vec::with_capacity(filters.len());
    let mut binds = Vec::new();

    for filter in filters {
        let Some(compiled) = compile_filter(filter, claims)? else {
            continue;
        };
        parts.push(format!("({})", compiled.sql));
        binds.extend(compiled.binds);
    }

    if parts.is_empty() {
        return Ok(None);
    }

    Ok(Some(Compiled {
        sql: parts.join(" AND "),
        binds,
    }))
}

fn compile_filter(filter: &Filter, claims: &Claims) -> Result<Option<Compiled>, ()> {
    match filter {
        Filter::And(children) => compile_and(children, claims),
        Filter::Or(children) => {
            if children.is_empty() {
                return Err(());
            }

            let mut parts = Vec::with_capacity(children.len());
            let mut binds = Vec::new();

            for child in children {
                let Some(compiled) = compile_filter(child, claims)? else {
                    continue;
                };
                parts.push(format!("({})", compiled.sql));
                binds.extend(compiled.binds);
            }

            if parts.is_empty() {
                return Err(());
            }

            Ok(Some(Compiled {
                sql: parts.join(" OR "),
                binds,
            }))
        }
        Filter::IsNull { field } => Ok(Some(Compiled {
            sql: format!("{} IS NULL", column_expr(field)),
            binds: Vec::new(),
        })),
        Filter::IsNotNull { field } => Ok(Some(Compiled {
            sql: format!("{} IS NOT NULL", column_expr(field)),
            binds: Vec::new(),
        })),
        Filter::In { field, values } => compile_in_list(field, values, true),
        Filter::Nin { field, values } => compile_in_list(field, values, false),
        Filter::InRef {
            field,
            claim,
            ref_table,
        } => compile_in_ref(field, claim, ref_table, claims, true),
        Filter::NinRef {
            field,
            claim,
            ref_table,
        } => compile_in_ref(field, claim, ref_table, claims, false),
        Filter::Compare { field, op, expected } => {
            let value = match expected {
                Expected::Literal(value) => json_to_text_bind(value),
                Expected::Claim(claim) => claims.resolve(claim).ok_or(())?,
            };
            Ok(Some(Compiled {
                sql: format!("{} {} ?", column_expr(field), op.sql()),
                binds: vec![value],
            }))
        }
    }
}

fn compile_in_list(field: &str, values: &[Value], positive: bool) -> Result<Option<Compiled>, ()> {
    if values.is_empty() {
        return Err(());
    }

    let placeholders = std::iter::repeat_n("?", values.len()).collect::<Vec<_>>().join(", ");
    let op_sql = if positive { "IN" } else { "NOT IN" };

    Ok(Some(Compiled {
        sql: format!("{} {} ({})", column_expr(field), op_sql, placeholders),
        binds: values.iter().map(json_to_text_bind).collect(),
    }))
}

fn compile_in_ref(
    field: &str,
    claim: &str,
    ref_table: &super::types::RefTable,
    claims: &Claims,
    positive: bool,
) -> Result<Option<Compiled>, ()> {
    let claim_value = claims.resolve(claim).ok_or(())?;
    let op_sql = if positive { "IN" } else { "NOT IN" };

    Ok(Some(Compiled {
        sql: format!(
            "{} {} (SELECT data->>'{}' FROM \"{}\" WHERE data->>'{}' = ? AND deleted_at IS NULL)",
            column_expr(field),
            op_sql,
            escape_ident(&ref_table.field),
            escape_ident(&ref_table.table),
            escape_ident(&ref_table.claim_field),
        ),
        binds: vec![claim_value],
    }))
}

fn match_filter(filter: &Filter, row: &Value, claims: &Claims) -> bool {
    match filter {
        Filter::And(children) => children.iter().all(|child| match_filter(child, row, claims)),
        Filter::Or(children) => children.iter().any(|child| match_filter(child, row, claims)),
        Filter::IsNull { field } => row_field(row, field).is_none_or(Value::is_null),
        Filter::IsNotNull { field } => row_field(row, field).is_some_and(|value| !value.is_null()),
        Filter::In { field, values } => {
            let Some(actual) = row_field(row, field) else {
                return false;
            };
            values.iter().any(|allowed| json_eq(actual, allowed))
        }
        Filter::Nin { field, values } => {
            let Some(actual) = row_field(row, field) else {
                return true;
            };
            !values.iter().any(|allowed| json_eq(actual, allowed))
        }
        Filter::InRef { .. } | Filter::NinRef { .. } => {
            // Membership needs the database — fail closed in-memory.
            false
        }
        Filter::Compare { field, op, expected } => {
            let Ok(expected_value) = resolve_expected(expected, claims) else {
                return false;
            };
            let Some(actual) = row_field(row, field) else {
                return false;
            };

            match op {
                CompareOp::Eq => json_eq(actual, &expected_value),
                CompareOp::Neq => !json_eq(actual, &expected_value),
                CompareOp::Gt => compare(actual, &expected_value).is_some_and(|o| o == std::cmp::Ordering::Greater),
                CompareOp::Gte => compare(actual, &expected_value).is_some_and(|o| o != std::cmp::Ordering::Less),
                CompareOp::Lt => compare(actual, &expected_value).is_some_and(|o| o == std::cmp::Ordering::Less),
                CompareOp::Lte => compare(actual, &expected_value).is_some_and(|o| o != std::cmp::Ordering::Greater),
            }
        }
    }
}

fn resolve_expected(expected: &Expected, claims: &Claims) -> Result<Value, ()> {
    match expected {
        Expected::Literal(value) => Ok(value.clone()),
        Expected::Claim(claim) => claims.resolve(claim).ok_or(()),
    }
}

fn row_field<'a>(row: &'a Value, field: &str) -> Option<&'a Value> {
    row.get(field)
        .or_else(|| row.get("data").and_then(|data| data.get(field)))
}

/// System columns compare as text so claim and literal binds, which are text, match their types.
/// Timestamps render as `2026-01-15T10:30:00Z`, which orders the same as the instants.
fn column_expr(field: &str) -> String {
    if field == "created_at" || field == "updated_at" {
        format!("to_char(\"{field}\" AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
    } else if SYSTEM_COLUMNS.contains(&field) {
        format!("\"{}\"::text", escape_ident(field))
    } else {
        format!("(data->>'{}')", escape_ident(field))
    }
}

fn escape_ident(value: &str) -> String {
    value.replace('"', "").replace('\'', "''")
}

fn json_to_text_bind(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(text.clone()),
        Value::Null => Value::Null,
        other => Value::String(other.to_string()),
    }
}

fn json_eq(left: &Value, right: &Value) -> bool {
    left == right
        || matches!((left, right), (Value::String(a), other) if a == &other.to_string())
        || matches!((left, right), (other, Value::String(b)) if &other.to_string() == b)
}

fn compare(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    match (as_f64(left), as_f64(right)) {
        (Some(a), Some(b)) => a.partial_cmp(&b),
        _ => Some(value_as_text(left)?.cmp(&value_as_text(right)?)),
    }
}

fn as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn value_as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}
