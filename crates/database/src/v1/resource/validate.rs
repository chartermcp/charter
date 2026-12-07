//! Attribute validation / projection for `create` (full) and `update`
//! (partial) request bodies against a resource's role-allowed fields.

use std::collections::{HashMap, HashSet};

use crate::db::ResourceField;
use crate::registry::values::{self, validate_field_value};
use kernel::validation::{ValidationErrors, Validator};
use serde_json::{Map, Value};

/// Validate the JSON:API envelope and resource attributes together,
/// aggregating every failure into one `ValidationErrors`. Unknown envelope
/// members and out-of-scope attributes are flagged as `unknown_field`; each
/// allowed field runs required + type-shape + declared rules, and the result
/// is a map ready to persist as the JSONB `data` column.
///
/// `server_filled` names fields an `eq` permission check will stamp after
/// this projection (claim or literal). Those keys are optional in the client
/// body even when the binding is `required = true`.
pub(super) fn project_and_validate(
    mut attributes: Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[ResourceField],
    server_filled: &HashSet<String>,
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for key in attributes.keys() {
        if !allowed_names.contains(key.as_str()) {
            v.push(key.clone(), "unknown_field", format!("field `{key}` is not allowed"));
        }
    }

    for field in allowed_fields {
        match attributes.remove(&field.name) {
            None | Some(Value::Null) => {
                if let Some(default) = field.default_value.as_ref()
                    && !default.is_null()
                {
                    out.insert(field.name.clone(), default.clone());
                } else if field.required && !server_filled.contains(&field.name) {
                    v.push(&field.name, "required", "must not be empty");
                }
            }
            Some(value) => {
                out.insert(field.name.clone(), value);
            }
        }
    }

    values::apply_generated(allowed_fields, &mut out);

    for field in allowed_fields {
        if let Some(value) = out.get(&field.name) {
            validate_field_value(&mut v, field, value);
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
    let allowed: HashMap<&str, &ResourceField> = allowed_fields.iter().map(|f| (f.name.as_str(), f)).collect();

    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for (key, value) in attributes {
        let Some(field) = allowed.get(key.as_str()) else {
            v.push(key.clone(), "unknown_field", format!("field `{key}` is not allowed"));
            continue;
        };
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

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    use std::collections::HashSet;

    use super::{Map, ResourceField, Value, project_and_validate, project_partial};

    fn no_server_filled() -> HashSet<String> {
        HashSet::new()
    }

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

    fn field_with_validations(name: &str, field_type: &str, required: bool, rules: Value) -> ResourceField {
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

        let err = project_and_validate(attributes, &Map::new(), &fields, &no_server_filled())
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

        let err = project_partial(attributes, &Map::new(), &fields).expect_err("invalid enum value must be rejected");
        let e = err.errors.iter().find(|e| e.field == "status").expect("status flagged");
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

        let err = project_and_validate(attributes, &Map::new(), &fields, &no_server_filled())
            .expect_err("short title must be rejected");
        let e = err.errors.iter().find(|e| e.field == "title").expect("title flagged");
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

        let err = project_and_validate(attributes, &Map::new(), &fields, &no_server_filled())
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

        let err = project_and_validate(attributes, &Map::new(), &fields, &no_server_filled())
            .expect_err("attribute outside the allowed set must be rejected");
        let e = err.errors.iter().find(|e| e.field == "data").expect("data flagged");
        assert_eq!(e.code, "unknown_field");
    }

    #[test]
    fn attribute_outside_allowed_set_is_unknown_field_on_partial_update() {
        // `listed_by` isn't in the update-action field set (mirrors the
        // agent-role permission in tests/fixtures/homes.toml).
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

        let err = project_and_validate(Map::new(), &envelope_extras, &fields, &no_server_filled())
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
            enum_values: Some(json!(["active", "pending"])),
            ..field("status", "enum", true)
        };
        let fields = vec![title, status];

        let err = project_and_validate(Map::new(), &Map::new(), &fields, &no_server_filled())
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
    fn eq_check_covered_required_field_may_be_omitted() {
        let title = field("title", "string", true);
        let author_id = field("author_id", "uuid", true);
        let fields = vec![title, author_id];
        let attributes = attrs(&json!({ "title": "hello" }));
        let server_filled = HashSet::from(["author_id".to_owned()]);

        let out = project_and_validate(attributes, &Map::new(), &fields, &server_filled)
            .expect("eq-check fields are optional in the client body");
        assert_eq!(out.get("title"), Some(&json!("hello")));
        assert!(
            !out.contains_key("author_id"),
            "projection leaves the stamp to apply_checks; got {out:?}"
        );
    }

    #[test]
    fn required_field_without_eq_check_still_422s_when_omitted() {
        let title = field("title", "string", true);
        let author_id = field("author_id", "uuid", true);
        let fields = vec![title, author_id];
        // Only author_id is server-filled; title stays client-required.
        let server_filled = HashSet::from(["author_id".to_owned()]);

        let err = project_and_validate(Map::new(), &Map::new(), &fields, &server_filled)
            .expect_err("title has no eq check and must stay required");
        assert!(
            err.errors.iter().any(|e| e.field == "title" && e.code == "required"),
            "{:?}",
            err.errors
        );
        assert!(
            !err.errors.iter().any(|e| e.field == "author_id"),
            "author_id is covered by an eq check: {:?}",
            err.errors
        );
    }

    #[test]
    fn default_value_is_written_when_the_client_omits_the_field() {
        let status = ResourceField {
            default_value: Some(json!("active")),
            enum_values: Some(json!(["active", "pending"])),
            ..field("status", "enum", true)
        };
        let out = project_and_validate(Map::new(), &Map::new(), &[status], &no_server_filled())
            .expect("default satisfies required");
        assert_eq!(out.get("status"), Some(&json!("active")));
    }

    #[test]
    fn create_composition_stamps_defaults_outside_the_write_allow_list() {
        // Create allow-list omits parse_status (users must not set it), but the
        // resource binding still carries defaultValue=pending. The create path
        // projects writable fields, then apply_defaults over every binding.
        let given_url = field("given_url", "string", true);
        let parse_status = ResourceField {
            default_value: Some(json!("pending")),
            enum_values: Some(json!(["pending", "complete", "failed"])),
            ..field("parse_status", "enum", false)
        };
        let attributes = attrs(&json!({ "given_url": "https://example.com/x" }));
        let mut out = project_and_validate(
            attributes,
            &Map::new(),
            std::slice::from_ref(&given_url),
            &no_server_filled(),
        )
        .expect("writable projection");
        assert!(
            !out.contains_key("parse_status"),
            "allow-list projection must not invent out-of-scope keys"
        );
        crate::registry::values::apply_defaults(&[given_url, parse_status], &mut out);
        assert_eq!(out.get("parse_status"), Some(&json!("pending")));
        assert_eq!(out.get("given_url"), Some(&json!("https://example.com/x")));
    }

    #[test]
    fn generated_from_slug_overwrites_client_value() {
        let title = field("title", "string", true);
        let slug = ResourceField {
            generated_from: Some(json!({
                "source_field": "title",
                "transform": "slug",
                "prefix": "post-"
            })),
            ..field("slug", "string", false)
        };
        let attributes = attrs(&json!({ "title": "Hello World", "slug": "forged" }));
        let out = project_and_validate(attributes, &Map::new(), &[title, slug], &no_server_filled()).expect("ok");
        assert_eq!(out.get("slug"), Some(&json!("post-hello-world")));
    }

    #[test]
    fn datetime_rejects_a_non_iso_string() {
        let fields = vec![field("published_at", "datetime", true)];
        let attributes = attrs(&json!({ "published_at": "not a date" }));
        let err =
            project_and_validate(attributes, &Map::new(), &fields, &no_server_filled()).expect_err("garbage datetime");
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "published_at" && e.code == "invalid_datetime"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn regex_alias_is_enforced_as_pattern() {
        let fields = vec![field_with_validations(
            "title",
            "string",
            true,
            json!([{ "rule": "regex", "pattern": "^[^<>]+$" }]),
        )];
        let attributes = attrs(&json!({ "title": "<nope>" }));
        let err = project_and_validate(attributes, &Map::new(), &fields, &no_server_filled()).expect_err("pattern");
        assert!(
            err.errors.iter().any(|e| e.field == "title" && e.code == "pattern"),
            "{:?}",
            err.errors
        );
    }

    #[test]
    fn multiple_failing_fields_aggregate_all_errors() {
        let fields = vec![
            field_with_validations("title", "string", true, json!([{ "rule": "minLength", "value": 3 }])),
            field_with_validations("bedrooms", "number", true, json!([{ "rule": "integer" }])),
        ];
        let attributes = attrs(&json!({ "title": "ab", "bedrooms": 2.5 }));

        let err = project_and_validate(attributes, &Map::new(), &fields, &no_server_filled())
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
