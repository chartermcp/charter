//! Synthesizes example request/response bodies from JSON Schemas, since the
//! generated `OpenAPI` spec carries schemas but no populated examples.
//! Pure and deterministic (fixed sample UUID/timestamp); no `unwrap`/`panic`.

use serde_json::{Map, Value, json};

/// A stable sample UUID (the canonical `OpenAPI` example value) so generated
/// docs don't churn between requests.
const SAMPLE_UUID: &str = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
/// A second stable sample UUID for the import `batch_id`, distinct from
/// [`SAMPLE_UUID`] so the import id and batch id read as different resources.
const SAMPLE_BATCH_UUID: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
/// UUID used for related-resource examples (`relationships` / `included`),
/// distinct from the primary row's [`SAMPLE_UUID`].
const SAMPLE_RELATED_UUID: &str = "9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d";
/// A stable sample timestamp for `date-time` fields.
const SAMPLE_DATETIME: &str = "2024-01-01T00:00:00Z";

/// Produce a representative value for one property schema. `name` is the
/// attribute key, used to make string examples read naturally.
pub(crate) fn scalar(name: &str, schema: &Value) -> Value {
    if let Some(default) = schema.get("default") {
        if !default.is_null() {
            return default.clone();
        }
    }
    if let Some(first) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
    {
        return first.clone();
    }

    match schema.get("type").and_then(Value::as_str) {
        Some("string") => match schema.get("format").and_then(Value::as_str) {
            // Relation FKs share `format: uuid` but point at another row.
            Some("uuid") if schema.get("x-charter-relation").is_some() => {
                json!(SAMPLE_RELATED_UUID)
            }
            Some("uuid") => json!(SAMPLE_UUID),
            Some("date-time") => json!(SAMPLE_DATETIME),
            _ => json!(format!("example {name}")),
        },
        Some("integer" | "number") => json!(42),
        Some("boolean") => json!(true),
        Some("array") if schema.get("x-charter-relation").is_some() => {
            json!([SAMPLE_RELATED_UUID])
        }
        Some("array") => json!([]),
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

/// `{ "data": { "type", "id", "attributes" } }` — create, replace, and update.
/// Relation ids are attributes. `relationships` and `included` are not part
/// of a write response.
pub(crate) fn write_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    json!({
        "data": {
            "type": type_name,
            "id": SAMPLE_UUID,
            "attributes": attributes(props),
        }
    })
}

/// `{ "data": { "type", "id", "attributes", "relationships" } }` — a single
/// resource response (as returned when related rows are sideloaded).
pub(crate) fn single_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    let (relationships, included) = relations_and_included(props);
    json!({
        "data": {
            "type": type_name,
            "id": SAMPLE_UUID,
            "attributes": attributes(props),
            "relationships": relationships,
        },
        "included": included,
    })
}

/// `{ "data": [obj], "meta": {…}, "included": […] }` — a list response. The
/// `meta` keys match `openapi::spec::collection_meta_schema`. When the
/// resource has relation fields, `relationships` / `included` illustrate a
/// `?include=` response.
pub(crate) fn collection_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    let (relationships, included) = relations_and_included(props);
    json!({
        "data": [
            {
                "type": type_name,
                "id": SAMPLE_UUID,
                "attributes": attributes(props),
                "relationships": relationships,
            }
        ],
        "meta": {
            "limit": 100,
            "offset": 0,
            "total": 1,
            "pages": 1,
            "currentPage": 1,
        },
        "included": included,
    })
}

/// JSON:API `relationships` linkages and flat `included` resources for every
/// attribute schema that carries `x-charter-relation`.
fn relations_and_included(props: &Map<String, Value>) -> (Value, Value) {
    let mut relationships = Map::new();
    let mut included = Vec::new();
    let mut seen_types = std::collections::BTreeSet::new();

    for (name, schema) in props {
        let Some(rel) = schema.get("x-charter-relation").and_then(Value::as_object) else {
            continue;
        };
        let Some(target) = rel.get("resource").and_then(Value::as_str) else {
            continue;
        };
        let link_name = rel
            .get("name")
            .and_then(Value::as_str)
            .filter(|alias| !alias.is_empty())
            .unwrap_or(name);
        let to_many = matches!(
            rel.get("type").and_then(Value::as_str),
            Some("one-to-many" | "many-to-many")
        ) || schema.get("type").and_then(Value::as_str) == Some("array");
        let data = if to_many {
            json!([{ "type": target, "id": SAMPLE_RELATED_UUID }])
        } else {
            json!({ "type": target, "id": SAMPLE_RELATED_UUID })
        };
        relationships.insert(link_name.to_owned(), json!({ "data": data }));
        if seen_types.insert(target.to_owned()) {
            included.push(json!({
                "type": target,
                "id": SAMPLE_RELATED_UUID,
                "attributes": {
                    "created_at": SAMPLE_DATETIME,
                    "name": format!("example {target}"),
                    "updated_at": SAMPLE_DATETIME,
                },
            }));
        }
    }

    (Value::Object(relationships), Value::Array(included))
}

/// The `csv_import_preview` (200) body for `?action=preview`. Mirrors
/// `openapi::spec::import_preview_response_schema`, with one unknown header
/// and one sampled type mismatch so the whole report shape is illustrated.
pub(crate) fn import_preview_envelope(type_name: &str, props: &Map<String, Value>) -> Value {
    let mut mapping: Vec<Value> = props
        .iter()
        .take(2)
        .map(|(name, schema)| {
            json!({
                "header": name,
                "field": name,
                "field_type": field_type_label(schema),
                "required": true,
                "sortable": true,
                "searchable": false,
                "unique": false,
                "display_name": Value::Null,
                "description": Value::Null,
                "content_type": Value::Null,
            })
        })
        .collect();
    // Unmatched header: null field + metadata.
    mapping.push(json!({
        "header": "extra_column",
        "field": Value::Null,
        "field_type": Value::Null,
        "required": Value::Null,
        "sortable": Value::Null,
        "searchable": Value::Null,
        "unique": Value::Null,
        "display_name": Value::Null,
        "description": Value::Null,
        "content_type": Value::Null,
    }));

    // A sampled coercion failure on the first mapped column, when there is one.
    let type_mismatches: Value = props.iter().next().map_or_else(
        || json!([]),
        |(name, schema)| {
            json!([{
                "header": name,
                "expected": field_type_label(schema),
                "sample_row": 3,
                "sample_value": "not-a-valid-value",
            }])
        },
    );

    json!({
        "data": {
            "type": "csv_import_preview",
            "id": type_name,
            "attributes": {
                "mapping": mapping,
                "unknown_headers": ["extra_column"],
                "missing_required": [],
                "type_mismatches": type_mismatches,
                "total_rows": 25,
            }
        }
    })
}

/// The `csv_import` (202) body for `?action=import`. Mirrors
/// `openapi::spec::import_accepted_response_schema`; fully static, since the
/// response doesn't vary by resource.
pub(crate) fn import_accepted_envelope() -> Value {
    json!({
        "data": {
            "type": "csv_import",
            "id": SAMPLE_UUID,
            "attributes": {
                "batch_id": SAMPLE_BATCH_UUID,
                "total_rows": 25,
                "batch_count": 3,
                "rows_per_job": 10,
                "status": "pending",
            }
        }
    })
}

/// Best-effort resource field-type label for a request-property schema, used
/// in the synthetic preview `mapping`.
fn field_type_label(schema: &Value) -> &'static str {
    if schema.get("x-charter-relation").is_some() {
        return "relation";
    }
    if schema.get("enum").is_some() {
        return "enum";
    }
    match schema.get("format").and_then(Value::as_str) {
        Some("uuid") => return "uuid",
        Some("date-time") => return "datetime",
        _ => {}
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => "string",
        Some("integer" | "number") => "number",
        Some("boolean") => "boolean",
        _ => "json",
    }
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
    fn collection_envelope_populates_relationships_and_included() {
        let mut props = Map::new();
        props.insert("name".to_owned(), json!({ "type": "string" }));
        props.insert(
            "state_id".to_owned(),
            json!({
                "type": "string",
                "format": "uuid",
                "x-charter-relation": {
                    "resource": "states",
                    "field": "id",
                    "type": "many-to-one",
                }
            }),
        );
        let env = collection_envelope("counties", &props);

        assert_eq!(
            env["data"][0]["attributes"]["state_id"],
            json!(SAMPLE_RELATED_UUID)
        );
        assert_eq!(
            env["data"][0]["relationships"]["state_id"]["data"],
            json!({ "type": "states", "id": SAMPLE_RELATED_UUID })
        );
        let included = env["included"].as_array().expect("included array");
        assert_eq!(included.len(), 1);
        assert_eq!(included[0]["type"], json!("states"));
        assert_eq!(included[0]["id"], json!(SAMPLE_RELATED_UUID));
    }

    #[test]
    fn single_envelope_populates_relationships_and_included() {
        let mut props = Map::new();
        props.insert(
            "listed_by".to_owned(),
            json!({
                "type": "string",
                "format": "uuid",
                "x-charter-relation": {
                    "resource": "users",
                    "field": "id",
                    "type": "many-to-one",
                    "name": "lister",
                }
            }),
        );
        let env = single_envelope("properties", &props);
        assert_eq!(
            env["data"]["relationships"]["lister"]["data"]["type"],
            json!("users")
        );
        assert_eq!(env["included"][0]["type"], json!("users"));
        assert!(
            env["data"]["relationships"].get("listed_by").is_none(),
            "the relationship key is the include alias"
        );
    }

    #[test]
    fn to_many_relationship_data_is_an_array() {
        let mut props = Map::new();
        props.insert(
            "tags".to_owned(),
            json!({
                "type": "array",
                "items": { "type": "string", "format": "uuid" },
                "x-charter-relation": {
                    "resource": "tags",
                    "field": "id",
                    "type": "many-to-many",
                    "name": "tags",
                }
            }),
        );
        let env = single_envelope("posts", &props);
        assert_eq!(
            env["data"]["attributes"]["tags"],
            json!([SAMPLE_RELATED_UUID])
        );
        assert_eq!(
            env["data"]["relationships"]["tags"]["data"],
            json!([{ "type": "tags", "id": SAMPLE_RELATED_UUID }])
        );
    }

    #[test]
    fn write_envelope_keeps_relation_ids_in_attributes() {
        let mut props = Map::new();
        props.insert(
            "tags".to_owned(),
            json!({
                "type": "array",
                "items": { "type": "string", "format": "uuid" },
                "x-charter-relation": {
                    "resource": "tags",
                    "field": "id",
                    "type": "many-to-many",
                }
            }),
        );
        let env = write_envelope("posts", &props);
        assert_eq!(
            env["data"]["attributes"]["tags"],
            json!([SAMPLE_RELATED_UUID])
        );
        assert!(env["data"].get("relationships").is_none());
        assert!(env.get("included").is_none());
    }

    #[test]
    fn field_type_label_maps_schema_to_resource_type() {
        assert_eq!(field_type_label(&json!({ "type": "string" })), "string");
        assert_eq!(field_type_label(&json!({ "type": "number" })), "number");
        assert_eq!(
            field_type_label(&json!({ "type": "string", "format": "uuid" })),
            "uuid"
        );
        assert_eq!(
            field_type_label(&json!({
                "type": "string",
                "format": "uuid",
                "x-charter-relation": { "resource": "users", "field": "id", "type": "many-to-one" }
            })),
            "relation"
        );
        assert_eq!(
            field_type_label(&json!({ "type": "string", "enum": ["a"] })),
            "enum"
        );
        assert_eq!(field_type_label(&json!({})), "json");
    }

    #[test]
    fn import_preview_envelope_shape() {
        let mut props = Map::new();
        props.insert("title".to_owned(), json!({ "type": "string" }));
        props.insert("price".to_owned(), json!({ "type": "number" }));
        let env = import_preview_envelope("properties", &props);

        assert_eq!(env["data"]["type"], json!("csv_import_preview"));
        assert_eq!(env["data"]["id"], json!("properties"));
        let attrs = &env["data"]["attributes"];

        let mapping = attrs["mapping"].as_array().unwrap();
        assert!(
            mapping
                .iter()
                .any(|m| m["header"] == json!("title") && m["field"] == json!("title")),
            "title column is mapped"
        );
        let unknown = mapping
            .iter()
            .find(|m| m["header"] == json!("extra_column"))
            .expect("unknown column present");
        assert!(unknown["field"].is_null(), "unknown column has null field");
        assert_eq!(attrs["unknown_headers"], json!(["extra_column"]));
        assert_eq!(attrs["missing_required"].as_array().unwrap().len(), 0);

        let mismatch = &attrs["type_mismatches"][0];
        assert!(mismatch["header"].is_string());
        assert!(mismatch["sample_row"].is_number());
        assert!(mismatch["sample_value"].is_string());
        assert_eq!(attrs["total_rows"], json!(25));
    }

    #[test]
    fn import_accepted_envelope_shape() {
        let env = import_accepted_envelope();
        assert_eq!(env["data"]["type"], json!("csv_import"));
        let attrs = &env["data"]["attributes"];
        for key in [
            "batch_id",
            "total_rows",
            "batch_count",
            "rows_per_job",
            "status",
        ] {
            assert!(attrs.get(key).is_some(), "attributes missing `{key}`");
        }
        assert_eq!(attrs["status"], json!("pending"));
        // No `links`: the import/batch tracking routes aren't served, so we
        // don't advertise dangling URIs.
        assert!(
            env["data"].get("links").is_none(),
            "import response carries no links block"
        );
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
