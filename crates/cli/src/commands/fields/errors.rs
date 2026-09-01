//! `charter fields`-specific wiring over [`crate::registry_errors`]: just the
//! "field" noun and the `fields_resource_id_name_key` unique-constraint
//! message.

use registry::RegistryError;

/// Render a [`RegistryError`] as a CLI-facing error for `charter fields`.
///
/// `resource` names the resource a field belongs to, when the caller has one
/// in hand (e.g. `charter fields create` under a resource); `charter fields
/// list` is unscoped across all resources and has none.
pub(super) fn render_registry_error(err: RegistryError, resource: Option<&str>) -> crate::CliError {
    let unique =
        |constraint: &str, value: Option<&str>| field_unique_message(constraint, value, resource);
    crate::registry_errors::render_registry_error(err, "field", Some(&unique))
}

/// `fields_resource_id_name_key` is the auto-generated Postgres name for the
/// `fields` table's `UNIQUE (resource_id, name)`
/// (`crates/db/src/schema.rs`). Because it's a compound key, the detail
/// string's extracted value is `"<resource_id>, <name>"` — the caller's
/// `resource` name is used instead of the raw uuid, and only the trailing
/// segment (the field name) is shown.
fn field_unique_message(
    constraint: &str,
    value: Option<&str>,
    resource: Option<&str>,
) -> Option<String> {
    if constraint != "metadata_fields_resource_id_name_key" {
        return None;
    }
    let name = value
        .and_then(|value| value.rsplit(',').next())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    Some(match (name, resource) {
        (Some(name), Some(resource)) => {
            format!("a field named `{name}` already exists on resource `{resource}`")
        }
        (Some(name), None) => format!("a field named `{name}` already exists on this resource"),
        (None, Some(resource)) => {
            format!("a field with that name already exists on resource `{resource}`")
        }
        (None, None) => "a field with that name already exists on this resource".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use validation::{FieldError, ValidationErrors};

    use super::*;

    #[test]
    fn render_registry_error_not_found() {
        let rendered = render_registry_error(RegistryError::NotFound, Some("posts")).to_string();

        assert_eq!(rendered, "field not found");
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

        let rendered = render_registry_error(RegistryError::Validation(errors), Some("posts"));

        assert_eq!(rendered.code(), crate::Code::RegistryInvalid);
        assert_eq!(rendered.summary(), "invalid field");
        assert_eq!(rendered.fields()[0].field, "name");
        assert_eq!(rendered.fields()[0].code, "required");
        assert_eq!(rendered.fields()[0].message, "must not be empty");
    }

    #[test]
    fn unique_violation_names_field_and_resource_for_compound_key() {
        let err = db::Error::UniqueViolation {
            constraint: Some("metadata_fields_resource_id_name_key".to_owned()),
            detail: Some(
                "Key (resource_id, name)=(8c3e2f1a-0000-0000-0000-000000000000, title) already exists."
                    .to_owned(),
            ),
        };

        let rendered =
            render_registry_error(RegistryError::Database(err), Some("posts")).to_string();

        assert_eq!(
            rendered,
            "a field named `title` already exists on resource `posts`"
        );
    }

    #[test]
    fn unique_violation_names_field_without_resource_when_resource_is_none() {
        let err = db::Error::UniqueViolation {
            constraint: Some("metadata_fields_resource_id_name_key".to_owned()),
            detail: Some(
                "Key (resource_id, name)=(8c3e2f1a-0000-0000-0000-000000000000, title) already exists."
                    .to_owned(),
            ),
        };

        let rendered = render_registry_error(RegistryError::Database(err), None).to_string();

        assert_eq!(
            rendered,
            "a field named `title` already exists on this resource"
        );
    }

    #[test]
    fn unique_violation_falls_back_to_generic_message_for_unrelated_constraint() {
        let err = db::Error::UniqueViolation {
            constraint: Some("some_other_constraint".to_owned()),
            detail: Some("Key (foo)=(bar) already exists.".to_owned()),
        };

        let rendered =
            render_registry_error(RegistryError::Database(err), Some("posts")).to_string();

        assert_eq!(
            rendered,
            "a record with `bar` already exists (constraint `some_other_constraint`)"
        );
    }

    #[test]
    fn unique_violation_with_malformed_detail_does_not_panic() {
        let err = db::Error::UniqueViolation {
            constraint: Some("metadata_fields_resource_id_name_key".to_owned()),
            detail: Some("not a postgres detail string".to_owned()),
        };

        let rendered =
            render_registry_error(RegistryError::Database(err), Some("posts")).to_string();

        assert_eq!(
            rendered,
            "a field with that name already exists on resource `posts`"
        );
    }
}
