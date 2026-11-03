//! Evaluate [`DbFilter`] predicates against a JSON attributes object.
//!
//! Used by Server-Sent Events subscribers to decide whether a lifecycle
//! notice's `before` / `after` attributes fall inside the caller's row scope
//! and list query filters without issuing another SQL round-trip.
//!
//! Text operators that the list parser stores as SQL `ILIKE` patterns
//! (`contains` / `starts_with` / `ends_with`, plus raw `like` / `ilike`) are
//! matched with the same wildcard rules as Postgres.

use crate::db::{DbFilter, DbFilterOp, DbFilterValue, FieldKind};

/// True when `attrs` satisfies every filter (AND). Non-object `attrs` never match.
#[must_use]
pub fn attributes_match_filters(attrs: &serde_json::Value, filters: &[DbFilter]) -> bool {
    let Some(obj) = attrs.as_object() else {
        return false;
    };
    filters.iter().all(|filter| match_one(obj, filter))
}

fn match_one(obj: &serde_json::Map<String, serde_json::Value>, filter: &DbFilter) -> bool {
    let raw = obj.get(filter.field.as_str());
    match filter.op {
        DbFilterOp::IsNull => raw.is_none_or(serde_json::Value::is_null),
        DbFilterOp::IsNotNull => raw.is_some_and(|v| !v.is_null()),
        DbFilterOp::Eq => values_eq(raw, &filter.value, filter.kind),
        // SQL `WHERE accessor <> $1` drops NULL / missing JSON keys (unknown).
        DbFilterOp::Neq => {
            if raw.is_none_or(serde_json::Value::is_null) {
                return false;
            }
            !values_eq(raw, &filter.value, filter.kind)
        }
        DbFilterOp::In => list_contains(raw, &filter.value, filter.kind),
        DbFilterOp::Nin => {
            if raw.is_none_or(serde_json::Value::is_null) {
                return false;
            }
            !list_contains(raw, &filter.value, filter.kind)
        }
        DbFilterOp::Gt => {
            cmp_ord(raw, &filter.value, filter.kind).is_some_and(std::cmp::Ordering::is_gt)
        }
        DbFilterOp::Gte => cmp_ord(raw, &filter.value, filter.kind).is_some_and(|o| !o.is_lt()),
        DbFilterOp::Lt => {
            cmp_ord(raw, &filter.value, filter.kind).is_some_and(std::cmp::Ordering::is_lt)
        }
        DbFilterOp::Lte => cmp_ord(raw, &filter.value, filter.kind).is_some_and(|o| !o.is_gt()),
        // Parser stores contains/starts_with/ends_with as ready-made ILIKE patterns.
        DbFilterOp::Contains
        | DbFilterOp::StartsWith
        | DbFilterOp::EndsWith
        | DbFilterOp::ILike => text_like(raw, &filter.value, true),
        DbFilterOp::Like => text_like(raw, &filter.value, false),
    }
}

fn values_eq(raw: Option<&serde_json::Value>, expected: &DbFilterValue, kind: FieldKind) -> bool {
    let Some(raw) = raw else {
        return false;
    };
    if raw.is_null() {
        return false;
    }
    match expected {
        DbFilterValue::Text(s) => match kind {
            FieldKind::Boolean => raw.as_bool().map(|b| b.to_string()) == Some(s.clone()),
            FieldKind::Number => number_from_value(raw)
                .zip(parse_number(s))
                .is_some_and(|(a, b)| a == b),
            FieldKind::Text | FieldKind::Timestamp => {
                value_as_text(raw).as_deref() == Some(s.as_str())
            }
        },
        DbFilterValue::Number(n) => number_from_value(raw) == Some(*n),
        DbFilterValue::Bool(b) => raw.as_bool() == Some(*b),
        DbFilterValue::List(_) | DbFilterValue::None => false,
    }
}

fn list_contains(
    raw: Option<&serde_json::Value>,
    expected: &DbFilterValue,
    kind: FieldKind,
) -> bool {
    let DbFilterValue::List(items) = expected else {
        return false;
    };
    let Some(raw) = raw else {
        return false;
    };
    if raw.is_null() {
        return false;
    }
    items
        .iter()
        .any(|item| values_eq(Some(raw), &DbFilterValue::Text(item.clone()), kind))
}

fn cmp_ord(
    raw: Option<&serde_json::Value>,
    expected: &DbFilterValue,
    kind: FieldKind,
) -> Option<std::cmp::Ordering> {
    let raw = raw?;
    if raw.is_null() {
        return None;
    }
    match kind {
        FieldKind::Number => {
            let left = number_from_value(raw)?;
            let right = match expected {
                DbFilterValue::Number(n) => *n,
                DbFilterValue::Text(s) => parse_number(s)?,
                DbFilterValue::Bool(_) | DbFilterValue::List(_) | DbFilterValue::None => {
                    return None;
                }
            };
            left.partial_cmp(&right)
        }
        FieldKind::Text | FieldKind::Timestamp => {
            let left = value_as_text(raw)?;
            let right = match expected {
                DbFilterValue::Text(s) => s.as_str(),
                DbFilterValue::Number(n) => return Some(left.cmp(&n.to_string())),
                DbFilterValue::Bool(b) => return Some(left.cmp(&b.to_string())),
                DbFilterValue::List(_) | DbFilterValue::None => return None,
            };
            Some(left.as_str().cmp(right))
        }
        FieldKind::Boolean => None,
    }
}

fn text_like(
    raw: Option<&serde_json::Value>,
    expected: &DbFilterValue,
    case_insensitive: bool,
) -> bool {
    let DbFilterValue::Text(pattern) = expected else {
        return false;
    };
    let Some(hay) = raw.and_then(value_as_text) else {
        return false;
    };
    let (hay, pat) = if case_insensitive {
        (hay.to_lowercase(), pattern.to_lowercase())
    } else {
        (hay, pattern.clone())
    };
    like_match(&hay, &pat)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LikeTok {
    /// `%` — any run of characters (including empty).
    Any,
    /// `_` — exactly one character.
    One,
    Lit(char),
}

/// Tokenize a SQL LIKE pattern. `\` escapes the next character (including
/// `%`, `_`, and `\`), matching Postgres and SQLite `ESCAPE '\'` used with
/// [`crate::db::escape_like_pattern`].
fn tokenize_like(pattern: &str) -> Vec<LikeTok> {
    let mut out = Vec::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(escaped) => out.push(LikeTok::Lit(escaped)),
                None => out.push(LikeTok::Lit('\\')),
            },
            '%' => {
                // Collapse consecutive `%` — they are redundant and would
                // multiply work for a naive matcher.
                if out.last() != Some(&LikeTok::Any) {
                    out.push(LikeTok::Any);
                }
            }
            '_' => out.push(LikeTok::One),
            other => out.push(LikeTok::Lit(other)),
        }
    }
    out
}

/// SQL LIKE match with `\` as the escape character.
///
/// Uses a single-star backtrack (glob-style) scan: O(hay × pattern) rather
/// than exponential nested retries per `%`. Safe for the validated
/// `like`/`ilike` caps (200 chars, 10 wildcards) on every SSE notice.
fn like_match(hay: &str, pattern: &str) -> bool {
    let hay: Vec<char> = hay.chars().collect();
    let pat = tokenize_like(pattern);
    let mut hi = 0usize;
    let mut pi = 0usize;
    let mut star_p: Option<usize> = None;
    let mut star_h = 0usize;

    while hi < hay.len() {
        if pi < pat.len() {
            match pat[pi] {
                LikeTok::Lit(c) if hay[hi] == c => {
                    hi += 1;
                    pi += 1;
                    continue;
                }
                LikeTok::One => {
                    hi += 1;
                    pi += 1;
                    continue;
                }
                LikeTok::Any => {
                    star_p = Some(pi);
                    star_h = hi;
                    pi += 1;
                    continue;
                }
                LikeTok::Lit(_) => {}
            }
        }
        if let Some(sp) = star_p {
            pi = sp + 1;
            star_h += 1;
            hi = star_h;
            continue;
        }
        return false;
    }
    while pi < pat.len() && pat[pi] == LikeTok::Any {
        pi += 1;
    }
    pi == pat.len()
}

fn value_as_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Null | serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            None
        }
    }
}

fn number_from_value(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => parse_number(s),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Array(_)
        | serde_json::Value::Object(_) => None,
    }
}

fn parse_number(s: &str) -> Option<f64> {
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::attributes_match_filters;
    use crate::db::{DbFilter, DbFilterOp, DbFilterValue, FieldKind, escape_like_pattern};
    use serde_json::json;

    fn eq_text(field: &str, value: &str) -> DbFilter {
        DbFilter {
            field: field.to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Eq,
            value: DbFilterValue::Text(value.to_owned()),
        }
    }

    fn contains(field: &str, raw: &str) -> DbFilter {
        DbFilter {
            field: field.to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Contains,
            value: DbFilterValue::Text(format!("%{}%", escape_like_pattern(raw))),
        }
    }

    fn neq_text(field: &str, value: &str) -> DbFilter {
        DbFilter {
            field: field.to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Neq,
            value: DbFilterValue::Text(value.to_owned()),
        }
    }

    #[test]
    fn empty_filters_always_match() {
        assert!(attributes_match_filters(&json!({}), &[]));
    }

    #[test]
    fn eq_matches_string_attribute() {
        let attrs = json!({ "status": "draft" });
        assert!(attributes_match_filters(
            &attrs,
            &[eq_text("status", "draft")]
        ));
        assert!(!attributes_match_filters(
            &attrs,
            &[eq_text("status", "published")]
        ));
    }

    #[test]
    fn contains_uses_stored_ilike_pattern() {
        let attrs = json!({ "title": "Hello World" });
        assert!(attributes_match_filters(
            &attrs,
            &[contains("title", "hello")]
        ));
        assert!(!attributes_match_filters(
            &attrs,
            &[contains("title", "missing")]
        ));
    }

    #[test]
    fn contains_respects_escaped_percent_in_needle() {
        let attrs = json!({ "title": "save 100% now" });
        assert!(attributes_match_filters(
            &attrs,
            &[contains("title", "100%")]
        ));
    }

    #[test]
    fn neq_rejects_missing_and_null_like_sql() {
        assert!(!attributes_match_filters(
            &json!({}),
            &[neq_text("status", "draft")]
        ));
        assert!(!attributes_match_filters(
            &json!({ "status": null }),
            &[neq_text("status", "draft")]
        ));
        assert!(attributes_match_filters(
            &json!({ "status": "published" }),
            &[neq_text("status", "draft")]
        ));
        assert!(!attributes_match_filters(
            &json!({ "status": "draft" }),
            &[neq_text("status", "draft")]
        ));
    }

    #[test]
    fn like_match_finishes_quickly_on_wildcard_dense_near_miss() {
        use super::like_match;
        use std::time::{Duration, Instant};

        // Cap-legal shape that would explode a nested-backtracking matcher.
        let pattern = "%a%a%a%a%a%a%a%a%a%b";
        let hay = "a".repeat(80);
        let start = Instant::now();
        assert!(!like_match(&hay, pattern));
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "LIKE match took {:?}; expected linear-time finish",
            start.elapsed()
        );
    }
}
