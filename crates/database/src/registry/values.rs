//! Runtime checks for a resource field's JSON value: type shape, declared
//! `validations[]`, defaults, and `generated_from` transforms.
//!
//! Shared by the HTTP write path and CSV import so a rule declared once cannot
//! mean two different things.

use crate::db::ResourceField;
use kernel::validation::{Validator, apply_declared_validations, validate_named_value};
use serde_json::{Map, Value};
use uuid::Uuid;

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
        let transform = gf.get("transform").and_then(Value::as_str).unwrap_or("trim");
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
    let to_many = field.relation().is_some_and(|rel| rel.cardinality.is_to_many());
    if to_many {
        let Some(items) = value.as_array() else {
            v.push(name, "invalid_type", "must be an array of UUID strings");
            return;
        };
        for (i, item) in items.iter().enumerate() {
            let Some(s) = item.as_str() else {
                v.push(format!("{name}[{i}]"), "invalid_type", "must be a UUID string");
                continue;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(format!("{name}[{i}]"), "invalid_uuid", "must be a valid UUID");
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
