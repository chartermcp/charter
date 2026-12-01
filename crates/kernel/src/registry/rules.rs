//! Shared validation constants and shape-checking helpers for the registry
//! layer, called by the HTTP handlers, MCP tools, and config importer.

use crate::validation::Validator;
use crate::validation::rules::{one_of, required_str};
use serde_json::Value;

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
/// Not used by the config importer: `kernel::registry_config::types::Action` is already a
/// closed enum enforced by serde during parsing.
pub const HTTP_ACTIONS: &[&str] = &["create", "read", "update", "delete"];

/// Declarative field-validation rules the write path actually runs.
pub const VALIDATION_RULES: &[&str] =
    &["minLength", "maxLength", "integer", "min", "max", "pattern"];

/// Canonical name for a validation `rule` key, including documented aliases.
#[must_use]
pub fn canonicalize_rule(name: &str) -> Option<&'static str> {
    Some(match name {
        "minLength" | "min_length" => "minLength",
        "maxLength" | "max_length" => "maxLength",
        "integer" => "integer",
        "min" | "minValue" | "min_value" => "min",
        "max" | "maxValue" | "max_value" => "max",
        "pattern" | "regex" => "pattern",
        _ => return None,
    })
}

/// `generated_from.transform` values the write path applies.
pub const GENERATED_TRANSFORMS: &[&str] =
    &["slug", "lowercase", "uppercase", "trim", "prefix", "suffix"];

/// Relation cardinalities the include resolver and write path support.
pub const RELATION_CARDINALITIES: &[&str] =
    &["many-to-one", "one-to-one", "one-to-many", "many-to-many"];

/// Permission `filters` operators the row-level evaluator understands.
pub const FILTER_OPERATORS: &[&str] = &[
    "eq",
    "neq",
    "gt",
    "gte",
    "lt",
    "lte",
    "in",
    "nin",
    "is_null",
    "is_not_null",
];

/// Permission `checks` operators the write path applies.
///
/// `eq` always injects the resolved value. `in` only validates when the
/// client wrote the field (create always; PATCH when the key was present).
pub const CHECK_OPERATORS: &[&str] = &["eq", "in"];

/// True when `name` is one of the row's own columns.
///
/// A field with one of these names is stored but never readable back: the API
/// response copies a record's fields into `attributes`, then writes the row's
/// own `created_at`/`updated_at` over them.
pub fn is_standard_column(name: &str) -> bool {
    crate::db::STANDARD_COLUMNS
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
    let lower = name.to_ascii_lowercase();
    if lower.starts_with(crate::db::RESERVED_TABLE_PREFIX) {
        return Err((
            "reserved_prefix",
            format!(
                "must not start with `{}`; that prefix is reserved for Charter's own tables, \
                 and a resource using it would share their storage",
                crate::db::RESERVED_TABLE_PREFIX
            ),
        ));
    }
    if lower.starts_with(crate::db::RELATION_JUNCTION_PREFIX) {
        return Err((
            "reserved_prefix",
            format!(
                "must not start with `{}`; that prefix is reserved for Charter-managed \
                 many-to-many junction tables",
                crate::db::RELATION_JUNCTION_PREFIX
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
                match obj.get("field").and_then(Value::as_str) {
                    Some("id") | None => {}
                    Some(other) => v.push(
                        "relations.field",
                        "invalid_value",
                        format!(
                            "`{other}` is not supported; v1 relations resolve the target row by `id`"
                        ),
                    ),
                }
                match obj.get("type").and_then(Value::as_str) {
                    Some(cardinality) => {
                        v.check("relations.type", &cardinality, |s| {
                            one_of(s, RELATION_CARDINALITIES)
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
            let Some(obj) = entry.as_object() else {
                v.push(
                    format!("validations[{i}]"),
                    "invalid_rule",
                    "must be an object with a string `rule` key",
                );
                continue;
            };
            let Some(rule_name) = obj.get("rule").and_then(Value::as_str) else {
                v.push(
                    format!("validations[{i}]"),
                    "invalid_rule",
                    "must be an object with a string `rule` key",
                );
                continue;
            };
            if canonicalize_rule(rule_name).is_none() {
                v.push(
                    format!("validations[{i}].rule"),
                    "invalid_rule",
                    format!(
                        "unknown validation rule `{rule_name}`; must be one of: {}",
                        VALIDATION_RULES.join(", ")
                    ),
                );
            }
        }
    }

    if let Some(gf) = generated_from {
        match gf.as_object() {
            Some(obj) => {
                match obj.get("source_field").and_then(Value::as_str) {
                    Some(source_field) => {
                        if !siblings.contains(&source_field) {
                            v.push(
                                "generated_from",
                                "unknown_source_field",
                                format!(
                                    "source_field `{source_field}` is not bound to this resource"
                                ),
                            );
                        }
                    }
                    None => v.push(
                        "generated_from",
                        "invalid_value",
                        "must be an object with a string `source_field`",
                    ),
                }
                match obj.get("transform").and_then(Value::as_str) {
                    Some(transform) => {
                        v.check("generated_from.transform", &transform, |s| {
                            one_of(s, GENERATED_TRANSFORMS)
                        });
                    }
                    None => v.push(
                        "generated_from.transform",
                        "required",
                        "generated_from.transform is required",
                    ),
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

/// Row columns a permission `fields` list may name besides bound fields.
const PERMISSION_ROW_COLUMNS: &[&str] = &["id", "created_at", "updated_at"];

/// Validate permission `fields`/`filters`/`checks` against the operator
/// catalogs. When `known_fields` is `Some`, names must be a bound field or
/// one of [`PERMISSION_ROW_COLUMNS`].
pub fn check_permission_shape(
    v: &mut Validator,
    fields: &[String],
    filters: Option<&[Value]>,
    checks: Option<&[Value]>,
    known_fields: Option<&[&str]>,
) {
    if let Some(known) = known_fields {
        for (i, name) in fields.iter().enumerate() {
            if name.trim().is_empty() {
                continue;
            }
            if !is_known_permission_field(name, known) {
                v.push(
                    format!("fields[{i}]"),
                    "unknown_field",
                    format!("`{name}` is not a field on this resource"),
                );
            }
        }
    }
    check_constraint_array(v, "filters", filters, FILTER_OPERATORS, known_fields);
    check_constraint_array(v, "checks", checks, CHECK_OPERATORS, known_fields);
}

fn is_known_permission_field(name: &str, known: &[&str]) -> bool {
    PERMISSION_ROW_COLUMNS.contains(&name) || known.contains(&name)
}

fn check_constraint_array(
    v: &mut Validator,
    prefix: &str,
    entries: Option<&[Value]>,
    allowed_ops: &[&str],
    known_fields: Option<&[&str]>,
) {
    let Some(entries) = entries else {
        return;
    };
    for (i, entry) in entries.iter().enumerate() {
        let Some(obj) = entry.as_object() else {
            v.push(
                format!("{prefix}[{i}]"),
                "invalid_value",
                "must be an object with a string `field` key",
            );
            continue;
        };
        match obj.get("field").and_then(Value::as_str) {
            Some(field) if !field.trim().is_empty() => {
                if let Some(known) = known_fields
                    && !is_known_permission_field(field, known)
                {
                    v.push(
                        format!("{prefix}[{i}].field"),
                        "unknown_field",
                        format!("`{field}` is not a field on this resource"),
                    );
                }
            }
            Some(_) | None => v.push(
                format!("{prefix}[{i}].field"),
                "required",
                "field is required",
            ),
        }
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        if !allowed_ops.contains(&operator) {
            v.push(
                format!("{prefix}[{i}].operator"),
                "invalid_value",
                format!(
                    "`{operator}` is not supported; must be one of: {}",
                    allowed_ops.join(", ")
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::validation::Validator;
    use serde_json::json;

    use super::{check_binding_shape, check_field_shape};

    fn errs(v: Validator) -> Vec<(String, &'static str)> {
        v.finish().map_or_else(
            |e| e.errors.into_iter().map(|e| (e.field, e.code)).collect(),
            |()| Vec::new(),
        )
    }

    #[test]
    fn not_reserved_table_prefix_rejects_charters_namespace() {
        for name in [
            "metadata_users",
            "metadata_",
            "Metadata_users",
            "rel_posts__tags",
            "rel_",
        ] {
            let (code, _) = super::not_reserved_table_prefix(name).expect_err(name);
            assert_eq!(code, "reserved_prefix", "{name}");
        }
    }

    #[test]
    fn not_reserved_table_prefix_accepts_names_outside_it() {
        for name in ["posts", "metadata", "_metadata_users", "relations"] {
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
    fn relation_missing_field_is_allowed() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "type": "many-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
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
    fn relation_accepts_one_to_one() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "profiles", "type": "one-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_accepts_one_to_many() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "posts", "type": "one-to-many" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_accepts_many_to_many() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "tags", "type": "many-to-many" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_defaults_missing_field_to_id() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "type": "many-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert!(errs(v).is_empty());
    }

    #[test]
    fn relation_rejects_a_non_id_target_field() {
        let mut v = Validator::new();
        let relations = json!({ "resource": "users", "field": "email", "type": "many-to-one" });
        check_field_shape(&mut v, "relation", None, Some(&relations));
        assert_eq!(
            errs(v),
            vec![("relations.field".to_owned(), "invalid_value")]
        );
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
    fn check_binding_shape_flags_unknown_rule_and_missing_rule_key() {
        let mut v = Validator::new();
        let vals = [json!({ "rule": "required" }), json!({ "min": 3 })];
        check_binding_shape(&mut v, Some(&vals), None, &[]);
        assert_eq!(
            errs(v),
            vec![
                ("validations[0].rule".to_owned(), "invalid_rule"),
                ("validations[1]".to_owned(), "invalid_rule"),
            ]
        );
    }

    #[test]
    fn check_binding_shape_rejects_generated_from_missing_source_field() {
        let mut v = Validator::new();
        let gf = json!({ "template": "{{x}}" });
        check_binding_shape(&mut v, None, Some(&gf), &[]);
        let got = errs(v);
        assert!(
            got.iter()
                .any(|(f, c)| f == "generated_from" && *c == "invalid_value"),
            "{got:?}"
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
        let gf = json!({ "source_field": "slug", "transform": "slug" });
        check_binding_shape(&mut v, None, Some(&gf), &["title"]);
        assert_eq!(
            errs(v),
            vec![("generated_from".to_owned(), "unknown_source_field")]
        );
    }

    #[test]
    fn check_binding_shape_accepts_generated_from_naming_a_sibling() {
        let mut v = Validator::new();
        let gf = json!({ "source_field": "title", "transform": "slug" });
        check_binding_shape(&mut v, None, Some(&gf), &["title"]);
        assert!(errs(v).is_empty());
    }
}
