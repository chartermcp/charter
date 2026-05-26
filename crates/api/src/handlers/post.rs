use std::collections::HashSet;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use db::{FieldRow, Record};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::rules::{max_length, one_of, required_str};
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

#[derive(Debug, Deserialize)]
pub(crate) struct CreateData {
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    #[serde(default)]
    pub attributes: Map<String, Value>,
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

    let attributes = match project_and_validate(&body.data.attributes, &ctx.allowed_fields) {
        Ok(attrs) => attrs,
        Err(errors) => return errors.into_response(),
    };

    match state.client.insert(resource_name, &Value::Object(attributes)).await {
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

/// Drop any attribute not in `allowed_fields`, then validate each kept value
/// against the field's `field_type`, `required`, and `enum_values`. Returns
/// the projected map ready to write to `data`, or an aggregated error doc.
fn project_and_validate(
    attributes: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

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
                if field.required && field.default_value.is_none() {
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
        }
        "boolean" if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
        }
        "datetime" | "timestamp" if !value.is_string() => {
            v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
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
