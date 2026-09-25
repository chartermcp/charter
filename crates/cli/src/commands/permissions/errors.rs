//! `charter permissions`-specific wiring over [`crate::registry_errors`]:
//! just the "permission" noun and the
//! `permissions_resource_id_role_action_key` unique-constraint message.

use kernel::registry::RegistryError;

/// Render a [`RegistryError`] as a CLI-facing error for `charter permissions`.
///
/// `resource` names the resource a permission belongs to, when the caller
/// has one in hand (e.g. `charter permissions create` under a resource);
/// `charter permissions ls` is unscoped across all resources and has
/// none.
pub(super) fn render_registry_error(err: RegistryError, resource: Option<&str>) -> crate::CliError {
    let unique = |constraint: &str, value: Option<&str>| {
        permission_unique_message(constraint, value, resource)
    };
    crate::registry_errors::render_registry_error(err, "permission", Some(&unique))
}

/// `permissions_resource_id_role_action_key` is the auto-generated Postgres
/// name for the `permissions` table's `UNIQUE (resource_id, role, action)`
/// (`crates/db/src/schema.rs`). Because it's a compound key, the detail
/// string's extracted value is `"<resource_id>, <role>, <action>"` — the
/// caller's `resource` name is used instead of the raw uuid, and only the
/// role and action segments are shown.
fn permission_unique_message(
    constraint: &str,
    value: Option<&str>,
    resource: Option<&str>,
) -> Option<String> {
    if constraint != "metadata_permissions_resource_id_role_action_key" {
        return None;
    }
    let role_action = value.and_then(|value| {
        let mut segments = value.split(',').map(str::trim);
        let _resource_id = segments.next()?;
        let role = segments.next()?;
        let action = segments.next()?;
        (segments.next().is_none() && !role.is_empty() && !action.is_empty())
            .then(|| (role.to_owned(), action.to_owned()))
    });
    Some(match (role_action, resource) {
        (Some((role, action)), Some(resource)) => {
            format!("a permission for role `{role}` to `{action}` `{resource}` already exists")
        }
        (Some((role, action)), None) => {
            format!("a permission for role `{role}` to `{action}` already exists on this resource")
        }
        (None, Some(resource)) => {
            format!("a permission for that role and action already exists on resource `{resource}`")
        }
        (None, None) => {
            "a permission for that role and action already exists on this resource".to_owned()
        }
    })
}

#[cfg(test)]
mod tests {
    use kernel::validation::{FieldError, ValidationErrors};

    use super::*;

    #[test]
    fn render_registry_error_not_found() {
        let rendered = render_registry_error(RegistryError::NotFound, Some("posts")).to_string();

        assert_eq!(rendered, "permission not found");
    }

    #[test]
    fn render_registry_error_validation_labels_invalid_permission() {
        let errors = ValidationErrors {
            errors: vec![FieldError {
                field: "role".to_owned(),
                code: "required",
                message: "must not be empty".to_owned(),
            }],
        };

        let rendered = render_registry_error(RegistryError::Validation(errors), Some("posts"));

        assert_eq!(rendered.code(), crate::Code::RegistryInvalid);
        assert_eq!(rendered.summary(), "invalid permission");
        assert_eq!(rendered.fields()[0].field, "role");
        assert_eq!(rendered.fields()[0].code, "required");
        assert_eq!(rendered.fields()[0].message, "must not be empty");
    }

    #[test]
    fn unique_violation_names_role_action_and_resource_for_compound_key() {
        let err = kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_permissions_resource_id_role_action_key".to_owned()),
            detail: Some(
                "Key (resource_id, role, action)=(8c3e2f1a-0000-0000-0000-000000000000, editor, read) already exists."
                    .to_owned(),
            ),
        };

        let rendered =
            render_registry_error(RegistryError::Database(err), Some("posts")).to_string();

        assert_eq!(
            rendered,
            "a permission for role `editor` to `read` `posts` already exists"
        );
    }

    #[test]
    fn unique_violation_names_role_and_action_without_resource_when_resource_is_none() {
        let err = kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_permissions_resource_id_role_action_key".to_owned()),
            detail: Some(
                "Key (resource_id, role, action)=(8c3e2f1a-0000-0000-0000-000000000000, editor, read) already exists."
                    .to_owned(),
            ),
        };

        let rendered = render_registry_error(RegistryError::Database(err), None).to_string();

        assert_eq!(
            rendered,
            "a permission for role `editor` to `read` already exists on this resource"
        );
    }

    #[test]
    fn unique_violation_falls_back_to_generic_message_for_unrelated_constraint() {
        let err = kernel::db::Error::UniqueViolation {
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
        let err = kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_permissions_resource_id_role_action_key".to_owned()),
            detail: Some("not a postgres detail string".to_owned()),
        };

        let rendered =
            render_registry_error(RegistryError::Database(err), Some("posts")).to_string();

        assert_eq!(
            rendered,
            "a permission for that role and action already exists on resource `posts`"
        );
    }

    #[test]
    fn unique_violation_with_wrong_segment_count_is_treated_as_unparseable() {
        let err = kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_permissions_resource_id_role_action_key".to_owned()),
            detail: Some(
                "Key (resource_id, role)=(8c3e2f1a-0000-0000-0000-000000000000, editor) already exists."
                    .to_owned(),
            ),
        };

        let rendered =
            render_registry_error(RegistryError::Database(err), Some("posts")).to_string();

        assert_eq!(
            rendered,
            "a permission for that role and action already exists on resource `posts`"
        );
    }
}
