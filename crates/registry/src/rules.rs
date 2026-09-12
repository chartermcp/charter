//! Shared validation constants and shape-checking helpers for the registry
//! layer, called by the HTTP handlers, MCP tools, and config importer.

use serde_json::Value;
use validation::Validator;
use validation::rules::{one_of, required_str};

/// Max length for identifier-shaped names (resource/field/role); matches the
/// Postgres identifier limit.
pub const NAME_MAX: usize = 63;

/// Max length for short free-text fields (`display_name`, `content_type`).
pub const SHORT_TEXT_MAX: usize = 255;

/// Max length for long free-text fields (`description`).
pub const LONG_TEXT_MAX: usize = 4096;

/// Allow-list for the `action` field on the HTTP metadata API and the MCP
/// tool surface.
///
/// Not used by the config importer: `config::types::Action` is already a
/// closed enum enforced by serde during parsing.
pub const HTTP_ACTIONS: &[&str] = &["create", "read", "update", "delete"];

/// True when `name` is one of the row's own columns.
///
/// A field with one of these names is stored but never readable back: the API
/// response copies a record's fields into `attributes`, then writes the row's
/// own `created_at`/`updated_at` over them.
pub fn is_standard_column(name: &str) -> bool {
    db::STANDARD_COLUMNS
        .iter()
        .any(|(column, _)| *column == name)
}

/// Reject a resource name inside Charter's own table namespace.
///
/// A resource's data table is its name verbatim, so `metadata_users` would
/// mount straight onto the auth table: reads would return operator records,
/// and deleting the resource would drop it. Compared case-insensitively so it
/// still holds if the lowercase check is ever relaxed.
pub fn not_reserved_table_prefix(name: &str) -> Result<(), (&'static str, String)> {
    if name
        .to_ascii_lowercase()
        .starts_with(db::RESERVED_TABLE_PREFIX)
    {
        return Err((
            "reserved_prefix",
            format!(
                "must not start with `{}`; that prefix is reserved for Charter's own tables, \
                 and a resource using it would share their storage",
                db::RESERVED_TABLE_PREFIX
            ),
        ));
    }
    Ok(())
}

/// Validate the `enum_values`/`relations` shape for a field against its
/// *effective* type (post-write type/values, not just the request body —
/// callers resolve this for creates vs. partial updates).
pub fn check_field_shape(
    v: &mut Validator,
    field_type: &str,
    enum_values: Option<&[String]>,
    relations: Option<&Value>,
) {
    if field_type == "enum" {
        match enum_values {
            Some(vals) if !vals.is_empty() => {
                for (i, value) in vals.iter().enumerate() {
                    v.check(&format!("enum_values[{i}]"), &value.as_str(), |s| {
                        required_str(s)
                    });
                }
            }
            _ => v.push(
                "enum_values",
                "required",
                "must contain at least one value when type is `enum`",
            ),
        }
    }

    if field_type == "relation" {
        match relations.and_then(Value::as_object) {
            Some(obj) => {
                if obj.get("resource").and_then(Value::as_str).is_none() {
                    v.push(
                        "relations.resource",
                        "required",
                        "relations.resource is required for relation fields",
                    );
                }
                if obj.get("field").and_then(Value::as_str).is_none() {
                    v.push(
                        "relations.field",
                        "required",
                        "relations.field is required for relation fields",
                    );
                }
                match obj.get("type").and_then(Value::as_str) {
                    Some(cardinality) => {
                        v.check("relations.type", &cardinality, |s| {
                            one_of(s, &["many-to-one", "one-to-many", "many-to-many"])
                        });
                    }
                    None => v.push(
                        "relations.type",
                        "required",
                        "relations.type is required for relation fields",
                    ),
                }
            }
            _ => v.push(
                "relations",
                "required",
                "relations object is required when type is `relation`",
            ),
        }
    }
}

/// Validate a resource↔field binding's `validations`/`generated_from` shape.
///
/// DB-free so `crates/config` can reuse it without a `Database` handle.
/// `siblings` are the names of the resource's other bound fields, used to
/// check `generated_from.source_field`.
pub fn check_binding_shape(
    v: &mut Validator,
    validations: Option<&[Value]>,
    generated_from: Option<&Value>,
    siblings: &[&str],
) {
    if let Some(entries) = validations {
        for (i, entry) in entries.iter().enumerate() {
            let has_rule = entry
                .as_object()
                .and_then(|obj| obj.get("rule"))
                .and_then(Value::as_str)
                .is_some();
            if !has_rule {
                v.push(
                    format!("validations[{i}]"),
                    "invalid_rule",
                    "must be an object with a string `rule` key",
                );
            }
        }
    }

    if let Some(gf) = generated_from {
        match gf
            .as_object()
            .and_then(|obj| obj.get("source_field"))
            .and_then(Value::as_str)
        {
            Some(source_field) => {
                if !siblings.contains(&source_field) {
                    v.push(
                        "generated_from",
                        "unknown_source_field",
                        format!("source_field `{source_field}` is not bound to this resource"),
                    );
                }
            }
            None => v.push(
                "generated_from",
                "invalid_value",
                "must be an object with a string `source_field`",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use validation::Validator;

    use super::{check_binding_shape, check_field_shape};

    fn errs(v: Validator) -> Vec<(String, &'static str)> {
        v.finish().map_or_else(
            |e| e.errors.into_iter().map(|e| (e.field, e.code)).collect(),
            |()| Vec::new(),
        )
    }

    #[test]
    fn not_reserved_table_prefix_rejects_charters_namespace() {
        for name in ["metadata_users", "metadata_", "Metadata_users"] {
            let (code, _) = super::not_reserved_table_prefix(name).expect_err(name);
            assert_eq!(code, "reserved_prefix", "{name}");
        }
    }

    #[test]
    fn not_reserved_table_prefix_accepts_names_outside_it() {
        for name in ["posts", "metadata", "_metadata_users"] {
            assert!(super::not_reserved_table_prefix(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn enum_with_values_passes() {
        let mut v = Validator::new();
        check_field_shape(
            &mut v,
            "enum",
            Some(&["a".to_owned(), "b".to_owned()]),
            None,
        );
        assert!(errs(v).is_empty());
    }

    #[test]
    fn enum_without_values_is_required() {
        let mut v = Validator::new();
        check_field_shape(&mut v, "enum", None, None);
        assert_eq!(errs(v), vec![("enum_values".to_owned(), "required")]);
    }

    #[test]
    fn enum_with_empty_vec_is_required() {
        let mut v = Validator::new();
        check_field_shape(&mut v, "enum", Some(&[]), None);
        assert_eq!(errs(v), vec![("enum_values".to_owned(), "required")]);
    }

    #[test]
    fn enum_with_blank_value_is_required_on_the_element() {
        let mut v = Validator::new();
        check_field_shape(&mut v, "enum", Some(&["  ".to_owned()]), None);
        assert_eq!(errs(v), vec![("enum_values[0]".to_owned(), "required")]);
    }

    #[test]
    fn relation_with_full_valid_object_passes() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "field": "id", "type": "many-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_missing_resource() {
        let mut v = Validator::new();
        let relations = json!({ "field": "id", "type": "many-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert_eq!(errs(v), vec![("relations.resource".to_owned(), "required")]);
    }

    #[test]
    fn relation_missing_field() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "type": "many-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert_eq!(errs(v), vec![("relations.field".to_owned(), "required")]);
    }

    #[test]
    fn relation_missing_type() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "field": "id" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert_eq!(errs(v), vec![("relations.type".to_owned(), "required")]);
    }

    #[test]
    fn relation_with_invalid_cardinality() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "field": "id", "type": "sideways" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert_eq!(
            errs(v),
            vec![("relations.type".to_owned(), "invalid_value")]
        );
    }

    #[test]
    fn relation_with_valid_cardinality_one_to_many() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "field": "id", "type": "one-to-many" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_with_valid_cardinality_many_to_many() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "field": "id", "type": "many-to-many" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_missing_entirely() {
        let mut v = Validator::new();
        check_field_shape(&mut v, "relation", None, None);
        assert_eq!(errs(v), vec![("relations".to_owned(), "required")]);
    }

    #[test]
    fn non_enum_non_relation_type_ignores_both_inputs() {
        let mut v = Validator::new();
        check_field_shape(&mut v, "string", None, None);
        assert!(errs(v).is_empty());

        let mut v = Validator::new();
        check_field_shape(&mut v, "string", Some(&[]), Some(&json!({})));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn check_binding_shape_accepts_no_validations_or_generated_from() {
        let mut v = Validator::new();
        check_binding_shape(&mut v, None, None, &[]);
        assert!(errs(v).is_empty());
    }

    #[test]
    fn check_binding_shape_rejects_a_validations_entry_without_a_rule_key() {
        let mut v = Validator::new();
        let vals = [json!({ "min": 3 })];
        check_binding_shape(&mut v, Some(&vals), None, &[]);
        assert_eq!(errs(v), vec![("validations[0]".to_owned(), "invalid_rule")]);
    }

    #[test]
    fn check_binding_shape_rejects_a_non_object_validations_entry() {
        let mut v = Validator::new();
        let vals = [json!("not-an-object")];
        check_binding_shape(&mut v, Some(&vals), None, &[]);
        assert_eq!(errs(v), vec![("validations[0]".to_owned(), "invalid_rule")]);
    }

    #[test]
    fn check_binding_shape_accepts_a_validations_entry_with_a_rule_key() {
        let mut v = Validator::new();
        let vals = [json!({ "rule": "min_length", "value": 3 })];
        check_binding_shape(&mut v, Some(&vals), None, &[]);
        assert!(errs(v).is_empty());
    }

    #[test]
    fn check_binding_shape_flags_only_the_bad_entry_among_several() {
        let mut v = Validator::new();
        let vals = [json!({ "rule": "required" }), json!({ "min": 3 })];
        check_binding_shape(&mut v, Some(&vals), None, &[]);
        assert_eq!(errs(v), vec![("validations[1]".to_owned(), "invalid_rule")]);
    }

    #[test]
    fn check_binding_shape_rejects_generated_from_missing_source_field() {
        let mut v = Validator::new();
        let gf = json!({ "template": "{{x}}" });
        check_binding_shape(&mut v, None, Some(&gf), &[]);
        assert_eq!(
            errs(v),
            vec![("generated_from".to_owned(), "invalid_value")]
        );
    }

    #[test]
    fn check_binding_shape_rejects_generated_from_that_is_not_an_object() {
        let mut v = Validator::new();
        let gf = json!("slug");
        check_binding_shape(&mut v, None, Some(&gf), &[]);
        assert_eq!(
            errs(v),
            vec![("generated_from".to_owned(), "invalid_value")]
        );
    }

    #[test]
    fn check_binding_shape_rejects_generated_from_with_unknown_source_field() {
        let mut v = Validator::new();
        let gf = json!({ "source_field": "slug" });
        check_binding_shape(&mut v, None, Some(&gf), &["title"]);
        assert_eq!(
            errs(v),
            vec![("generated_from".to_owned(), "unknown_source_field")]
        );
    }

    #[test]
    fn check_binding_shape_accepts_generated_from_naming_a_sibling() {
        let mut v = Validator::new();
        let gf = json!({ "source_field": "title" });
        check_binding_shape(&mut v, None, Some(&gf), &["title"]);
        assert!(errs(v).is_empty());
    }
}
