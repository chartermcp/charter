//! `charter fields`-specific wiring over [`crate::registry_errors`]: just the
//! "field" noun and the `metadata_fields_name_key` unique-constraint message.

use database::registry::RegistryError;

/// Render a [`RegistryError`] as a CLI-facing error for `charter fields`.
pub(super) fn render_registry_error(err: RegistryError) -> crate::CliError {
    crate::registry_errors::render_registry_error(err, "field", Some(&field_unique_message))
}

/// `metadata_fields_name_key` is the auto-generated Postgres name for
/// `metadata_fields`' `name text NOT NULL UNIQUE` (`crates/db/src/schema.rs`).
fn field_unique_message(constraint: &str, value: Option<&str>) -> Option<String> {
    if constraint != "metadata_fields_name_key" {
        return None;
    }
    Some(value.map_or_else(
        || "a field with that name already exists".to_owned(),
        |name| format!("a field named `{name}` already exists"),
    ))
}

#[cfg(test)]
mod tests {
    use kernel::validation::{FieldError, ValidationErrors};

    use super::*;

    #[test]
    fn render_registry_error_not_found() {
        let rendered = render_registry_error(RegistryError::NotFound).to_string();

        assert_eq!(rendered, "field not found");
    }

    #[test]
    fn render_registry_error_bound() {
        let rendered = render_registry_error(RegistryError::Bound { count: 2 });

        assert_eq!(rendered.code(), crate::Code::RegistryBound);
        assert!(rendered.to_string().contains('2'), "{rendered}");
    }

    #[test]
    fn render_registry_error_validation_labels_invalid_field() {
        let errors = ValidationErrors {
            errors: vec![FieldError {
                field: "name".to_owned(),
                code: "required",
                message: "must not be empty".to_owned(),
            }],
        };

        let rendered = render_registry_error(RegistryError::Validation(errors));

        assert_eq!(rendered.code(), crate::Code::RegistryInvalid);
        assert_eq!(rendered.summary(), "invalid field");
        assert_eq!(rendered.fields()[0].field, "name");
        assert_eq!(rendered.fields()[0].code, "required");
        assert_eq!(rendered.fields()[0].message, "must not be empty");
    }

    #[test]
    fn unique_violation_names_the_field() {
        let err = database::db::Error::UniqueViolation {
            constraint: Some("metadata_fields_name_key".to_owned()),
            detail: Some("Key (name)=(title) already exists.".to_owned()),
        };

        let rendered = render_registry_error(RegistryError::Database(err)).to_string();

        assert_eq!(rendered, "a field named `title` already exists");
    }

    #[test]
    fn unique_violation_falls_back_to_generic_message_for_unrelated_constraint() {
        let err = database::db::Error::UniqueViolation {
            constraint: Some("some_other_constraint".to_owned()),
            detail: Some("Key (foo)=(bar) already exists.".to_owned()),
        };

        let rendered = render_registry_error(RegistryError::Database(err)).to_string();

        assert_eq!(
            rendered,
            "a record with `bar` already exists (constraint `some_other_constraint`)"
        );
    }

    #[test]
    fn unique_violation_with_malformed_detail_does_not_panic() {
        let err = database::db::Error::UniqueViolation {
            constraint: Some("metadata_fields_name_key".to_owned()),
            detail: Some("not a postgres detail string".to_owned()),
        };

        let rendered = render_registry_error(RegistryError::Database(err)).to_string();

        assert_eq!(rendered, "a field with that name already exists");
    }
}
