//! Runtime checks for a resource field's JSON value: type shape, declared
//! `validations[]`, defaults, and `generated_from` transforms.
//!
//! Shared by the HTTP write path and CSV import so a rule declared once cannot
//! mean two different things.

use crate::db::ResourceField;
use crate::types::FieldType;
use crate::validation::Validator;
use crate::validation::rules::{self, max_length, one_of, required_str};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::registry::rules::canonicalize_rule;

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// Apply each field's `default_value` when the client omitted the key.
pub fn apply_defaults(fields: &[ResourceField], attrs: &mut Map<String, Value>) {
    for field in fields {
        if attrs.contains_key(field.name.as_str()) {
            continue;
        }
        if let Some(default) = field.default_value.as_ref()
            && !default.is_null()
        {
            attrs.insert(field.name.clone(), default.clone());
        }
    }
}

/// Fill generated fields from their `source_field` using the declared transform.
///
/// Overwrites any client-supplied value for a generated field so a caller
/// cannot forge a slug.
pub fn apply_generated(fields: &[ResourceField], attrs: &mut Map<String, Value>) {
    for field in fields {
        let Some(gf) = field.generated_from.as_ref().and_then(Value::as_object) else {
            continue;
        };
        let Some(source) = gf.get("source_field").and_then(Value::as_str) else {
            continue;
        };
        let transform = gf
            .get("transform")
            .and_then(Value::as_str)
            .unwrap_or("trim");
        let Some(Value::String(src)) = attrs.get(source) else {
            continue;
        };
        let prefix = gf.get("prefix").and_then(Value::as_str).unwrap_or("");
        let suffix = gf.get("suffix").and_then(Value::as_str).unwrap_or("");
        let body = match transform {
            "slug" => slugify(src),
            "lowercase" => src.to_lowercase(),
            "uppercase" => src.to_uppercase(),
            "trim" => src.trim().to_owned(),
            _ => src.to_owned(),
        };
        let out = format!("{prefix}{body}{suffix}");
        attrs.insert(field.name.clone(), Value::String(out));
    }
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut pending_hyphen = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if pending_hyphen && !out.is_empty() {
                out.push('-');
            }
            pending_hyphen = false;
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() {
            pending_hyphen = true;
        }
    }
    out
}

/// Type-shape + declared-rule checks for one field value already present.
pub fn validate_field_value(v: &mut Validator, field: &ResourceField, value: &Value) {
    if field.field_type == "relation" {
        validate_relation_value(v, field, value);
        apply_declared_validations(v, field.name.as_str(), field.validations.as_ref(), value);
        return;
    }
    validate_named_value(
        v,
        field.name.as_str(),
        field.field_type.as_str(),
        field.required,
        field.enum_values.as_ref(),
        field.validations.as_ref(),
        value,
    );
}

fn validate_relation_value(v: &mut Validator, field: &ResourceField, value: &Value) {
    let name = field.name.as_str();
    let to_many = field
        .relation()
        .is_some_and(|rel| rel.cardinality.is_to_many());
    if to_many {
        let Some(items) = value.as_array() else {
            v.push(name, "invalid_type", "must be an array of UUID strings");
            return;
        };
        for (i, item) in items.iter().enumerate() {
            let Some(s) = item.as_str() else {
                v.push(
                    format!("{name}[{i}]"),
                    "invalid_type",
                    "must be a UUID string",
                );
                continue;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(
                    format!("{name}[{i}]"),
                    "invalid_uuid",
                    "must be a valid UUID",
                );
            }
        }
        return;
    }
    let Some(s) = value.as_str() else {
        v.push(name, "invalid_type", "must be a UUID string");
        return;
    };
    if Uuid::parse_str(s).is_err() {
        v.push(name, "invalid_uuid", "must be a valid UUID");
    }
}

/// Same as [`validate_field_value`] for callers that don't have a `ResourceField`.
#[expect(clippy::too_many_arguments)] // mirrors `ResourceField`'s columns; a wrapper type would only serve this and CSV
pub fn validate_named_value(
    v: &mut Validator,
    name: &str,
    field_type: &str,
    required: bool,
    enum_values: Option<&Value>,
    validations: Option<&Value>,
    value: &Value,
) {
    match FieldType::parse(field_type) {
        Some(FieldType::String) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if required && let Err((code, msg)) = required_str(s) {
                v.push(name, code, msg);
            }
            if let Err((code, msg)) = max_length(s, STRING_MAX) {
                v.push(name, code, msg);
            }
        }
        Some(FieldType::Text) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if required && let Err((code, msg)) = required_str(s) {
                v.push(name, code, msg);
            }
            if let Err((code, msg)) = max_length(s, TEXT_MAX) {
                v.push(name, code, msg);
            }
        }
        Some(FieldType::Number) if !value.is_number() => {
            v.push(name, "invalid_type", "must be a number");
            return;
        }
        Some(FieldType::Boolean) if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
            return;
        }
        Some(FieldType::Datetime | FieldType::Timestamp) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
                return;
            };
            if !is_iso8601(s) {
                v.push(
                    name,
                    "invalid_datetime",
                    "must be an ISO 8601 datetime string",
                );
            }
        }
        Some(FieldType::Uuid | FieldType::Relation) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a UUID string");
                return;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(name, "invalid_uuid", "must be a valid UUID");
            }
        }
        Some(FieldType::Enum) => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            let allowed: Vec<&str> = enum_values
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Err((code, msg)) = one_of(s, &allowed) {
                v.push(name, code, msg);
            }
        }
        Some(FieldType::Number | FieldType::Boolean | FieldType::Json) | None => {}
    }
    apply_declared_validations(v, name, validations, value);
}

fn is_iso8601(s: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(s).is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").is_ok()
        || chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn apply_declared_validations(
    v: &mut Validator,
    name: &str,
    validations: Option<&Value>,
    value: &Value,
) {
    let Some(arr) = validations.and_then(Value::as_array) else {
        return;
    };
    for rule in arr {
        let Some(obj) = rule.as_object() else {
            v.push(name, "invalid_rule", "validation rule must be an object");
            continue;
        };
        let Some(raw_name) = obj.get("rule").and_then(Value::as_str) else {
            v.push(name, "invalid_rule", "validation rule is missing `rule`");
            continue;
        };
        let Some(rule_name) = canonicalize_rule(raw_name) else {
            v.push(
                name,
                "invalid_rule",
                format!("unknown validation rule `{raw_name}`"),
            );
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
                let Some(s) = value.as_str() else { continue };
                let Some(pat) = obj
                    .get("pattern")
                    .and_then(Value::as_str)
                    .or_else(|| obj.get("value").and_then(Value::as_str))
                else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`pattern` needs a string `pattern` or `value`",
                    );
                    continue;
                };
                let flags = obj.get("flags").and_then(Value::as_str);
                if let Err((code, msg)) = rules::pattern_with_flags(s, pat, flags) {
                    v.push(name, code, msg);
                }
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
    use serde_json::{Map, json};

    use super::{apply_defaults, apply_generated, slugify};

    fn field(name: &str, default: Option<&serde_json::Value>) -> crate::db::ResourceField {
        serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "field_id": "00000000-0000-0000-0000-000000000000",
            "resource_id": "00000000-0000-0000-0000-000000000000",
            "name": name,
            "field_type": "string",
            "required": false,
            "sortable": false,
            "searchable": false,
            "is_unique": false,
            "default_value": default,
            "created_at": "2024-01-01T00:00:00Z",
            "updated_at": "2024-01-01T00:00:00Z",
        }))
        .expect("field")
    }

    #[test]
    fn slugify_collapses_punctuation() {
        assert_eq!(slugify("Hello, World!"), "hello-world");
        assert_eq!(slugify("  Already-slug  "), "already-slug");
    }

    #[test]
    fn lowercase_transform() {
        assert_eq!(slugify("AbC"), "abc");
    }

    #[test]
    fn apply_generated_overwrites_client_slug() {
        let field: crate::db::ResourceField = serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000000",
            "field_id": "00000000-0000-0000-0000-000000000000",
            "resource_id": "00000000-0000-0000-0000-000000000000",
            "name": "slug",
            "field_type": "string",
            "required": false,
            "sortable": false,
            "searchable": false,
            "is_unique": true,
            "generated_from": { "source_field": "title", "transform": "slug", "prefix": "post-" },
            "created_at": "2024-01-01T00:00:00Z",
            "updated_at": "2024-01-01T00:00:00Z",
        }))
        .expect("field");
        let mut attrs = Map::new();
        attrs.insert("title".to_owned(), json!("Hello World"));
        attrs.insert("slug".to_owned(), json!("forged"));
        apply_generated(&[field], &mut attrs);
        assert_eq!(attrs.get("slug"), Some(&json!("post-hello-world")));
    }

    #[test]
    fn apply_defaults_stamps_omitted_bindings_without_clobbering_present_keys() {
        let mut attrs = Map::new();
        attrs.insert("status".to_owned(), json!("unread"));
        let archive = json!("archive");
        let pending = json!("pending");
        apply_defaults(
            &[
                field("status", Some(&archive)),
                field("parse_status", Some(&pending)),
                field("excerpt", None),
            ],
            &mut attrs,
        );
        assert_eq!(attrs.get("status"), Some(&json!("unread")));
        assert_eq!(attrs.get("parse_status"), Some(&json!("pending")));
        assert!(!attrs.contains_key("excerpt"));
    }
}
