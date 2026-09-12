//! Attribute validation / projection for `create` (full) and `update`
//! (partial) request bodies against a resource's role-allowed fields.

use std::collections::{HashMap, HashSet};

use db::ResourceField;
use serde_json::{Map, Value};
use uuid::Uuid;
use validation::rules::{self, max_length, one_of, required_str};
use validation::{ValidationErrors, Validator};

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// Validate the JSON:API envelope and resource attributes together,
/// aggregating every failure into one `ValidationErrors`. Unknown envelope
/// members and out-of-scope attributes are flagged as `unknown_field`; each
/// allowed field runs required + type-shape + declared rules, and the result
/// is a map ready to persist as the JSONB `data` column.
pub(super) fn project_and_validate(
    mut attributes: Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[ResourceField],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

    // Absolute pointers distinguish envelope-level errors from attributes.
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
        match attributes.remove(&field.name) {
            None | Some(Value::Null) => {
                if field.required && !has_default(field) {
                    v.push(&field.name, "required", "must not be empty");
                }
            }
            Some(value) => {
                validate_field_value(&mut v, field, &value);
                out.insert(field.name.clone(), value);
            }
        }
    }

    v.finish().map(|()| out)
}

/// PATCH-flavored variant of [`project_and_validate`]: only attributes the
/// client sent are projected and type-checked; absent required fields are
/// preserved rather than flagged.
pub(super) fn project_partial(
    attributes: Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[ResourceField],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed: HashMap<&str, &ResourceField> = allowed_fields
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();

    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for (key, value) in attributes {
        let Some(field) = allowed.get(key.as_str()) else {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
            continue;
        };
        // Callers can't null out a required field via partial update; null
        // passes through only for optional fields.
        if matches!(value, Value::Null) {
            if field.required {
                v.push(&field.name, "required", "must not be empty");
                continue;
            }
            out.insert(field.name.clone(), Value::Null);
            continue;
        }
        validate_field_value(&mut v, field, &value);
        out.insert(field.name.clone(), value);
    }

    v.finish().map(|()| out)
}

/// Build the absolute JSON pointer `/data/<key>` with RFC 6901 escaping.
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
const fn has_default(field: &ResourceField) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}

fn validate_field_value(v: &mut Validator, field: &ResourceField, value: &Value) {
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
        // `json` and unknown types pass through untouched.
        _ => {}
    }
    apply_declared_validations(v, field, value);
}

/// Run the per-field declarative `validations` rules (`minLength`, `integer`,
/// `min`, `max`, …); skips a rule when the value's JSON shape doesn't match.
fn apply_declared_validations(v: &mut Validator, field: &ResourceField, value: &Value) {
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

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    use super::{Map, ResourceField, Value, project_and_validate, project_partial};

    /// Bare `ResourceField` fixture; tests override via struct-update syntax.
    fn field(name: &str, field_type: &str, required: bool) -> ResourceField {
        ResourceField {
            id: Uuid::nil(),
            resource_id: Uuid::nil(),
            field_id: Uuid::nil(),
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            required,
            sortable: false,
            searchable: false,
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

    fn enum_field(name: &str, required: bool, values: &[&str]) -> ResourceField {
        ResourceField {
            enum_values: Some(json!(values)),
            ..field(name, "enum", required)
        }
    }

    fn field_with_validations(
        name: &str,
        field_type: &str,
        required: bool,
        rules: Value,
    ) -> ResourceField {
        ResourceField {
            validations: Some(rules),
            ..field(name, field_type, required)
        }
    }

    fn attrs(value: &Value) -> Map<String, Value> {
        value.as_object().expect("object literal").clone()
    }

    #[test]
    fn enum_rejection_flags_field_on_create() {
        let fields = vec![enum_field(
            "property_type",
            true,
            &["house", "condo", "townhouse", "apartment"],
        )];
        let attributes = attrs(&json!({ "property_type": "spaceship" }));

        let err = project_and_validate(attributes, &Map::new(), &fields)
            .expect_err("invalid enum value must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "property_type")
            .expect("property_type flagged");
        assert_eq!(e.code, "invalid_value");
    }

    #[test]
    fn enum_rejection_flags_field_on_partial_update() {
        let fields = vec![enum_field("status", true, &["active", "pending", "sold"])];
        let attributes = attrs(&json!({ "status": "haunted" }));

        let err = project_partial(attributes, &Map::new(), &fields)
            .expect_err("invalid enum value must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "status")
            .expect("status flagged");
        assert_eq!(e.code, "invalid_value");
    }

    #[test]
    fn declared_min_length_violation_is_flagged() {
        let fields = vec![field_with_validations(
            "title",
            "string",
            true,
            json!([{ "rule": "minLength", "value": 3 }]),
        )];
        let attributes = attrs(&json!({ "title": "ab" }));

        let err = project_and_validate(attributes, &Map::new(), &fields)
            .expect_err("short title must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "title")
            .expect("title flagged");
        assert_eq!(e.code, "min_length");
    }

    #[test]
    fn declared_integer_violation_is_flagged() {
        let fields = vec![field_with_validations(
            "bedrooms",
            "number",
            true,
            json!([{ "rule": "integer" }]),
        )];
        let attributes = attrs(&json!({ "bedrooms": 2.5 }));

        let err = project_and_validate(attributes, &Map::new(), &fields)
            .expect_err("fractional bedrooms must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "bedrooms")
            .expect("bedrooms flagged");
        assert_eq!(e.code, "not_integer");
    }

    #[test]
    fn attribute_outside_allowed_set_is_unknown_field_on_create() {
        // No fields are allowed at all, so any attribute key — including a
        // literal `data` — is rejected as unknown.
        let fields: Vec<ResourceField> = vec![];
        let attributes = attrs(&json!({ "data": { "anything": "goes" } }));

        let err = project_and_validate(attributes, &Map::new(), &fields)
            .expect_err("attribute outside the allowed set must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "data")
            .expect("data flagged");
        assert_eq!(e.code, "unknown_field");
    }

    #[test]
    fn attribute_outside_allowed_set_is_unknown_field_on_partial_update() {
        // `listed_by` isn't in the update-action field set (mirrors the
        // agent-role permission in examples/homes.yaml).
        let fields: Vec<ResourceField> = vec![];
        let attributes = attrs(&json!({ "listed_by": Uuid::nil().to_string() }));

        let err = project_partial(attributes, &Map::new(), &fields)
            .expect_err("attribute outside the allowed set must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "listed_by")
            .expect("listed_by flagged");
        assert_eq!(e.code, "unknown_field");
    }

    #[test]
    fn envelope_extra_key_is_unknown_field_with_data_pointer() {
        let fields: Vec<ResourceField> = vec![];
        let envelope_extras = attrs(&json!({ "this": "that" }));

        let err = project_and_validate(Map::new(), &envelope_extras, &fields)
            .expect_err("envelope-level extra must be rejected");
        let e = err
            .errors
            .iter()
            .find(|e| e.field == "/data/this")
            .expect("/data/this flagged (data_pointer_for shape)");
        assert_eq!(e.code, "unknown_field");
        assert!(
            e.message.contains("this"),
            "error message should mention the key: {}",
            e.message
        );
    }

    #[test]
    fn missing_required_field_is_flagged_but_field_with_default_is_not() {
        let title = field("title", "string", true); // required, no default
        let status = ResourceField {
            default_value: Some(json!("active")),
            ..field("status", "enum", true) // required, but has a YAML default
        };
        let fields = vec![title, status];

        let err = project_and_validate(Map::new(), &Map::new(), &fields)
            .expect_err("missing required attributes must be rejected");
        let required_fields: Vec<&str> = err
            .errors
            .iter()
            .filter(|e| e.code == "required")
            .map(|e| e.field.as_str())
            .collect();
        assert!(
            required_fields.contains(&"title"),
            "title has no default and must be flagged: {required_fields:?}"
        );
        assert!(
            !required_fields.contains(&"status"),
            "status has a defaultValue and must not be flagged required: {required_fields:?}"
        );
    }

    #[test]
    fn multiple_failing_fields_aggregate_all_errors() {
        let fields = vec![
            field_with_validations(
                "title",
                "string",
                true,
                json!([{ "rule": "minLength", "value": 3 }]),
            ),
            field_with_validations("bedrooms", "number", true, json!([{ "rule": "integer" }])),
        ];
        let attributes = attrs(&json!({ "title": "ab", "bedrooms": 2.5 }));

        let err = project_and_validate(attributes, &Map::new(), &fields)
            .expect_err("both fields must be rejected");
        let fields_with_errors: Vec<&str> = err.errors.iter().map(|e| e.field.as_str()).collect();
        assert!(
            fields_with_errors.contains(&"title"),
            "expected title error, got {fields_with_errors:?}"
        );
        assert!(
            fields_with_errors.contains(&"bedrooms"),
            "expected bedrooms error, got {fields_with_errors:?}"
        );
    }
}
