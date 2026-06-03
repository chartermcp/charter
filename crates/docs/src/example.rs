//! Synthesizes example request/response bodies from JSON Schemas.
//!
//! The generated `OpenAPI` spec carries schemas but no populated example
//! bodies, so the docs site builds representative ones here. Pure and
//! deterministic (fixed sample UUID/timestamp) — no `unwrap`/`panic`, mirroring
//! `openapi::to_json_bytes`'s `unwrap_or_default` fallback.

use serde_json::{Map, Value, json};

/// A stable sample UUID (the canonical `OpenAPI` example value) so generated
/// docs don't churn between requests.
const SAMPLE_UUID: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
/// A stable sample timestamp for `date-time` fields.
const SAMPLE_DATETIME: &str = "2024-01-01T00:00:00Z";

/// Produce a representative value for one property schema. `name` is the
/// attribute key, used to make string examples read naturally.
pub(crate) fn scalar(name: &str, schema: &Value) -> Value {
    // A declared default is the most accurate example we can give.
    if let Some(default) = schema.get("default") {
        if !default.is_null() {
            return default.clone();
        }
    }
    // Enums: the first allowed value.
    if let Some(first) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
    {
        return first.clone();
    }

    match schema.get("type").and_then(Value::as_str) {
        Some("string") => match schema.get("format").and_then(Value::as_str) {
            Some("uuid") => json!(SAMPLE_UUID),
            Some("date-time") => json!(SAMPLE_DATETIME),
            _ => json!(format!("example {name}")),
        },
        Some("integer" | "number") => json!(42),
        Some("boolean") => json!(true),
        Some("array") => json!([]),
        // `json`-typed fields emit an empty schema (`{}`) with no `type`.
        _ => json!({}),
    }
}

/// Build an attributes object from a property-name → schema map.
pub(crate) fn attributes(props: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for (name, schema) in props {
        out.insert(name.clone(), scalar(name, schema));
    }
    Value::Object(out)
}

/// `{ "data": { "type", "attributes" } }` — a create/replace/update request.
pub(crate) fn request_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    json!({
        "data": {
            "type": type_name,
            "attributes": attributes(props),
        }
    })
}

/// `{ "data": { "type", "id", "attributes", "relationships" } }` — a single
/// resource response.
pub(crate) fn single_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    json!({
        "data": {
            "type": type_name,
            "id": SAMPLE_UUID,
            "attributes": attributes(props),
            "relationships": {},
        }
    })
}

/// `{ "data": [obj], "meta": {…}, "included": [] }` — a list response. The
/// `meta` keys match `openapi::spec::collection_meta_schema`.
pub(crate) fn collection_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    json!({
        "data": [
            {
                "type": type_name,
                "id": SAMPLE_UUID,
                "attributes": attributes(props),
                "relationships": {},
            }
        ],
        "meta": {
            "limit": 100,
            "offset": 0,
            "total": 1,
            "pages": 1,
            "currentPage": 1,
        },
        "included": [],
    })
}

/// A two-line CSV sample (header + one row) for the bulk-import endpoint.
pub(crate) fn csv_example(props: &Map<String, Value>) -> String {
    let header = props
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",");
    let row = props
        .iter()
        .map(|(name, schema)| cell(&scalar(name, schema)))
        .collect::<Vec<_>>()
        .join(",");
    format!("{header}\n{row}\n")
}

/// Render a scalar as a bare CSV cell (no quoting; examples avoid commas).
fn cell(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

/// Pretty-print a value as JSON. Falls back to `{}` on the (impossible)
/// serialization error so callers never handle an error path.
pub(crate) fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_wins_over_type() {
        let schema = json!({ "type": "string", "enum": ["a", "b"], "default": "b" });
        assert_eq!(scalar("status", &schema), json!("b"));
    }

    #[test]
    fn enum_uses_first_value() {
        let schema = json!({ "type": "string", "enum": ["house", "condo"] });
        assert_eq!(scalar("kind", &schema), json!("house"));
    }

    #[test]
    fn uuid_and_datetime_formats() {
        assert_eq!(
            scalar("id", &json!({ "type": "string", "format": "uuid" })),
            json!(SAMPLE_UUID)
        );
        assert_eq!(
            scalar("when", &json!({ "type": "string", "format": "date-time" })),
            json!(SAMPLE_DATETIME)
        );
    }

    #[test]
    fn plain_string_is_name_aware() {
        assert_eq!(
            scalar("title", &json!({ "type": "string", "maxLength": 255 })),
            json!("example title")
        );
    }

    #[test]
    fn json_field_emits_object() {
        assert_eq!(scalar("payload", &json!({})), json!({}));
    }

    #[test]
    fn request_envelope_shape() {
        let mut props = Map::new();
        props.insert("title".to_owned(), json!({ "type": "string" }));
        let env = request_envelope("properties", &props);
        assert_eq!(env["data"]["type"], json!("properties"));
        assert_eq!(env["data"]["attributes"]["title"], json!("example title"));
        assert!(env["data"].get("id").is_none(), "request has no id");
    }

    #[test]
    fn collection_envelope_meta_keys() {
        let props = Map::new();
        let env = collection_envelope("properties", &props);
        let meta = env["meta"].as_object().unwrap();
        for key in ["limit", "offset", "total", "pages", "currentPage"] {
            assert!(meta.contains_key(key), "meta missing `{key}`");
        }
        assert!(env["data"].is_array());
        assert!(env["included"].is_array());
    }

    #[test]
    fn csv_has_header_and_row() {
        let mut props = Map::new();
        props.insert("title".to_owned(), json!({ "type": "string" }));
        props.insert("price".to_owned(), json!({ "type": "number" }));
        let csv = csv_example(&props);
        let mut lines = csv.lines();
        assert_eq!(lines.next(), Some("price,title")); // BTreeMap order
        assert_eq!(lines.next(), Some("42,example title"));
    }
}
