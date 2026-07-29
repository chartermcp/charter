//! Shared validation constants and shape-checking helpers for the registry
//! layer.
//!
//! Moved from `crates/server/src/handlers/metadata/inputs.rs` (character-
//! identical for the parts `tests/tests/metadata_registry.rs` pins) so this
//! crate is the single place these rules live; the HTTP handlers, MCP tools,
//! and config importer all call through here instead of each declaring their
//! own copy that could drift.

use serde_json::Value;
use validation::Validator;
use validation::rules::{one_of, required_str};

/// Max length for identifier-shaped names (resource/field/role).
// matches Postgres identifier limit
pub const NAME_MAX: usize = 63;

/// Max length for short free-text fields (`display_name`, `content_type`).
pub const SHORT_TEXT_MAX: usize = 255;

/// Max length for long free-text fields (`description`).
pub const LONG_TEXT_MAX: usize = 4096;

// Note deliberately not moved here: `URL_MAX` (webhook URL length) stays in
// `crates/server/src/handlers/metadata/inputs.rs` — webhooks aren't a
// registry entity and have no MCP or config-import surface today.

/// Allow-list for the `action` field on the HTTP metadata API and the MCP
/// tool surface.
///
/// `crates/config` (the YAML/TOML importer) deliberately does NOT validate
/// against this list. `config::types::Action` is already a closed 5-variant
/// enum — the four CRUD verbs plus `import` — enforced by serde during
/// parsing, before import ever reaches this crate. Applying `HTTP_ACTIONS`
/// there would incorrectly reject the one action config allows that the HTTP
/// API and MCP do not.
pub const HTTP_ACTIONS: &[&str] = &["create", "read", "update", "delete"];

/// Validate the `enum_values`/`relations` shape for a field against its
/// *effective* type.
///
/// "Effective" matters for updates: a PATCH may change `type`, leave it
/// alone, or leave `enum_values`/`relations` untouched while changing
/// something else. The caller is responsible for resolving what the row's
/// type/`enum_values`/`relations` will actually be after the write — for a
/// create that's just the request body, for an update it's the request body
/// merged with the existing row (see `Fields::update`, which reads the row
/// first specifically to compute this). This function only sees the
/// resolved values, so it stays agnostic to create vs. update.
///
/// Ported from `CreateFieldInput::validate`'s `enum`/`relation` blocks in
/// the former `crates/server/src/handlers/metadata/inputs.rs`, with the same
/// field paths (`enum_values`, `enum_values[{i}]`, `relations`,
/// `relations.resource`, `relations.field`, `relations.type`) and the same
/// codes/messages — `tests/tests/metadata_registry.rs` asserts these.
///
/// One intentional addition versus the original: `relations.type` is now
/// checked against the known cardinality vocabulary
/// (`many-to-one`/`one-to-many`/`many-to-many`, matching `db::Cardinality` in
/// `crates/db/src/fields.rs`) via `one_of`, not just checked for presence as
/// a string. Absent still produces the original `required` error; present
/// but not one of the three values now produces an `invalid_value` error
/// instead of silently accepting garbage that `db::Cardinality::relation()`
/// would have quietly bucketed into `Unknown`.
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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use validation::Validator;

    use super::check_field_shape;

    fn errs(v: Validator) -> Vec<(String, &'static str)> {
        v.finish().map_or_else(
            |e| e.errors.into_iter().map(|e| (e.field, e.code)).collect(),
            |()| Vec::new(),
        )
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
}
