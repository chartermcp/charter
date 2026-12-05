//! JSON comparisons shared by [`super::TestResponse`].
//!
//! Partial matching follows rust-framework: objects may have extra keys, and
//! arrays may have extra items after the expected prefix. Exact matching
//! rejects both.

use serde::Serialize;
use serde_json::{Map, Value};

#[track_caller]
pub(super) fn to_json(value: impl Serialize) -> Value {
    match serde_json::to_value(value) {
        Ok(value) => value,
        Err(error) => panic!("the expected value should serialize: {error}"),
    }
}

pub(super) fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// Value at a dot path such as `errors.0.source.pointer`. An empty path is `value`.
pub(super) fn descend<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }

    path.split('.').try_fold(value, |current, segment| match current {
        Value::Object(object) => object.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|index| items.get(index)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    })
}

pub(super) fn len_of(value: &Value) -> Option<usize> {
    match value {
        Value::Array(items) => Some(items.len()),
        Value::Object(object) => Some(object.len()),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    }
}

/// First way `actual` fails to match `expected`, or `None` when it matches.
pub(super) fn difference(actual: &Value, expected: &Value, path: &str, exact: bool) -> Option<String> {
    if let (Value::Object(actual), Value::Object(expected)) = (actual, expected) {
        return object_difference(actual, expected, path, exact);
    }
    if let (Value::Array(actual), Value::Array(expected)) = (actual, expected) {
        return array_difference(actual, expected, path, exact);
    }
    if actual == expected {
        None
    } else {
        Some(format!("{} is {actual}", subject(path)))
    }
}

fn object_difference(
    actual: &Map<String, Value>,
    expected: &Map<String, Value>,
    path: &str,
    exact: bool,
) -> Option<String> {
    let missing = expected.iter().find_map(|(key, expected)| {
        let at = join(path, key);
        actual.get(key).map_or_else(
            || Some(format!("`{at}` is missing")),
            |actual| difference(actual, expected, &at, exact),
        )
    });
    if missing.is_some() || !exact {
        return missing;
    }
    let extra = actual.keys().find(|key| !expected.contains_key(*key))?;
    Some(format!("it has `{}` too", join(path, extra)))
}

fn array_difference(actual: &[Value], expected: &[Value], path: &str, exact: bool) -> Option<String> {
    let missing = expected.iter().enumerate().find_map(|(index, expected)| {
        let at = join(path, &index.to_string());
        actual.get(index).map_or_else(
            || Some(format!("`{at}` is missing")),
            |actual| difference(actual, expected, &at, exact),
        )
    });
    if missing.is_some() || !exact || actual.len() <= expected.len() {
        return missing;
    }
    let count = actual.len();
    let noun = if count == 1 { "item" } else { "items" };
    Some(format!("{} has {count} {noun}, not {}", subject(path), expected.len()))
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn subject(path: &str) -> String {
    if path.is_empty() {
        "the JSON".to_owned()
    } else {
        format!("`{path}`")
    }
}
