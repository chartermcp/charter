use std::collections::HashSet;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use db::{FieldRow, Record};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::rules::{self, max_length, one_of, required_str};
use validation::{Document, ErrorDocument, Valid, Validate, ValidationErrors, Validator};

use crate::AppState;
use crate::context::ResourceContext;

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// JSON:API request envelope for `POST /v1/{resource}`:
///
/// ```json
/// { "data": { "type": "<resource>", "attributes": { ... } } }
/// ```
///
/// `Validate` is a no-op because the meaningful checks (required, type-shape,
/// enum membership) depend on the per-request `ResourceContext` and are run
/// in the handler.
#[derive(Debug, Deserialize)]
pub(crate) struct CreateRequest {
    pub data: CreateData,
}

/// JSON:API resource object envelope for `POST /v1/{resource}`. The named
/// fields cover every member the JSON:API spec permits in a resource object
/// (`type`, `id`, `lid`, `attributes`, `relationships`, `links`, `meta`) so a
/// well-formed client request is never wrongly flagged as malformed. Anything
/// else falls into `extras` via `#[serde(flatten)]` and is surfaced as a
/// per-key `unknown_field` validation error pointing at `/data/<key>`.
#[derive(Debug, Deserialize)]
pub(crate) struct CreateData {
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    #[serde(default)]
    pub attributes: Map<String, Value>,
    // The remaining JSON:API envelope members are accepted (so we don't flag
    // them as unknown) but not consumed by this handler yet.
    #[allow(dead_code)]
    pub id: Option<Value>,
    #[allow(dead_code)]
    pub lid: Option<Value>,
    #[allow(dead_code)]
    pub relationships: Option<Value>,
    #[allow(dead_code)]
    pub links: Option<Value>,
    #[allow(dead_code)]
    pub meta: Option<Value>,
    /// Catch-all for envelope members the JSON:API spec doesn't define. The
    /// handler emits an `unknown_field` error for each entry.
    #[serde(flatten)]
    pub extras: Map<String, Value>,
}

impl Validate for CreateRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

/// `POST /v1/{resource}` — create a single record. The body is parsed as a
/// JSON:API document, projected to the caller-allowed fields, validated
/// against each field's declared `field_type`, `required`, and `enum_values`,
/// then inserted via the shared `Client`. Returns the freshly-created
/// resource object with status 201.
pub(crate) async fn create(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Valid(body): Valid<CreateRequest>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();

    if let Some(type_name) = body.data.type_name.as_deref() {
        if type_name != resource_name {
            return ErrorDocument::single(
                StatusCode::CONFLICT,
                "TYPE_MISMATCH",
                "Conflict",
                format!("`data.type` must be `{resource_name}`"),
            )
            .into_response_with(StatusCode::CONFLICT);
        }
    }

    let attributes = match project_and_validate(
        &body.data.attributes,
        &body.data.extras,
        &ctx.allowed_fields,
    ) {
        Ok(attrs) => attrs,
        Err(errors) => return errors.into_response(),
    };

    match state
        .client
        .insert(resource_name, &Value::Object(attributes))
        .await
    {
        Ok(record) => {
            let data = to_resource_object(resource_name, record, &ctx.allowed_fields);
            Document::new(data).into_response_with(StatusCode::CREATED)
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "insert failed");
            ErrorDocument::single(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                "Internal Server Error",
                "failed to create record",
            )
            .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Validate the JSON:API envelope and the resource attributes together,
/// aggregating every failure into one response.
///
/// - `envelope_extras`: members of `data` that aren't JSON:API standard (i.e.
///   anything other than `type`/`id`/`lid`/`attributes`/`relationships`/
///   `links`/`meta`). Each is flagged as `unknown_field` with pointer
///   `/data/<key>`.
/// - `attributes` ∩ `allowed_fields`: attributes outside the role+action's
///   allowed set are flagged as `unknown_field` at `/data/attributes/<key>`.
/// - For each allowed field, run required + type-shape + declared rules,
///   returning a projected map ready to persist as the JSONB `data` column.
fn project_and_validate(
    attributes: &Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

    // Envelope-level unknowns get absolute pointers (`/data/<key>`) so the
    // client knows the problem is the JSON:API envelope, not the attributes.
    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for key in attributes.keys() {
        if !allowed_names.contains(key.as_str()) {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
        }
    }

    for field in allowed_fields {
        match attributes.get(&field.name) {
            None | Some(Value::Null) => {
                if field.required && !has_default(field) {
                    v.push(&field.name, "required", "must not be empty");
                }
            }
            Some(value) => {
                validate_field_value(&mut v, field, value);
                out.insert(field.name.clone(), value.clone());
            }
        }
    }

    v.finish().map(|()| out)
}

/// Build the absolute JSON pointer `/data/<key>` with RFC 6901 escaping for
/// `~` and `/` inside the key. Used when reporting envelope-level errors,
/// where the `/data/attributes/` prefix applied by [`field_to_pointer`] would
/// be wrong.
fn data_pointer_for(key: &str) -> String {
    let mut out = String::with_capacity("/data/".len() + key.len());
    out.push_str("/data/");
    for c in key.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
    out
}

/// A field has a usable default when `default_value` is `Some(non-null)`.
/// The YAML sync stores `Value::Null` in the JSONB column for fields without
/// a declared default, so `Option::is_none()` alone is not enough — it would
/// treat every field as having a default and skip the `required` check.
const fn has_default(field: &FieldRow) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}

fn validate_field_value(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    match field.field_type.as_str() {
        "string" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if field.required {
                if let Err((code, msg)) = required_str(s) {
                    v.push(name, code, msg);
                }
            }
            if let Err((code, msg)) = max_length(s, STRING_MAX) {
                v.push(name, code, msg);
            }
        }
        "text" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if let Err((code, msg)) = max_length(s, TEXT_MAX) {
                v.push(name, code, msg);
            }
        }
        "number" if !value.is_number() => {
            v.push(name, "invalid_type", "must be a number");
            return;
        }
        "boolean" if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
            return;
        }
        "datetime" | "timestamp" if !value.is_string() => {
            v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
            return;
        }
        "uuid" | "relation" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a UUID string");
                return;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(name, "invalid_uuid", "must be a valid UUID");
            }
        }
        "enum" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            let allowed: Vec<&str> = field
                .enum_values
                .as_ref()
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Err((code, msg)) = one_of(s, &allowed) {
                v.push(name, code, msg);
            }
        }
        // `json` accepts any shape; unknown types pass through untouched.
        _ => {}
    }
    apply_declared_validations(v, field, value);
}

/// Run the per-field declarative `validations` rules (`minLength`, `integer`,
/// `min`, `max`, …) loaded from the field's `validations` JSONB. Skips when
/// the value's JSON shape doesn't match the rule (e.g. `minLength` on a
/// number) — the type-specific check above already reported that.
fn apply_declared_validations(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    let Some(arr) = field.validations.as_ref().and_then(Value::as_array) else {
        return;
    };
    for rule in arr {
        let Some(obj) = rule.as_object() else {
            v.push(name, "invalid_rule", "validation rule must be an object");
            continue;
        };
        let Some(rule_name) = obj.get("rule").and_then(Value::as_str) else {
            v.push(name, "invalid_rule", "validation rule is missing `rule`");
            continue;
        };
        match rule_name {
            "minLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(min) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`minLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = rules::min_length(s, min) {
                    v.push(name, code, msg);
                }
            }
            "maxLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(max) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`maxLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = max_length(s, max) {
                    v.push(name, code, msg);
                }
            }
            "integer" => {
                let Some(n) = value.as_f64() else { continue };
                if let Err((code, msg)) = rules::integer(n) {
                    v.push(name, code, msg);
                }
            }
            "min" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`min` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::min(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "max" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`max` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::max(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "pattern" => {
                v.push(
                    name,
                    "invalid_rule",
                    "`pattern` validation is not yet implemented",
                );
            }
            other => {
                v.push(
                    name,
                    "invalid_rule",
                    format!("unknown validation rule `{other}`"),
                );
            }
        }
    }
}

fn rule_usize(obj: &Map<String, Value>) -> Option<usize> {
    let n = obj.get("value")?.as_u64()?;
    usize::try_from(n).ok()
}

fn to_resource_object(resource: &str, record: Record, allowed_fields: &[FieldRow]) -> Value {
    let source = if let Value::Object(map) = record.data {
        map
    } else {
        Map::new()
    };
    let mut attributes = Map::new();
    for field in allowed_fields {
        if let Some(value) = source.get(&field.name) {
            attributes.insert(field.name.clone(), value.clone());
        }
    }
    attributes.insert("created_at".into(), json!(record.created_at));
    attributes.insert("updated_at".into(), json!(record.updated_at));
    json!({
        "type": resource,
        "id": record.id.to_string(),
        "attributes": attributes,
    })
}
