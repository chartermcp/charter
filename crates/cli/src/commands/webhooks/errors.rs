//! Constraint messages for `charter webhooks`.

use kernel::validation::ValidationErrors;

use crate::error::{CliError, Code};

/// Render a database error, naming a duplicate webhook when the unique name
/// constraint is the one that fired.
pub(super) fn render(err: kernel::db::Error) -> CliError {
    crate::registry_errors::render_database_error(err, Some(&unique_name))
}

/// A validation failure, with one entry per field.
pub(super) fn invalid(errors: ValidationErrors) -> CliError {
    CliError::new(Code::RegistryInvalid, "invalid webhook").with_fields(errors.errors)
}

/// `metadata_webhooks_name_key` is the name Postgres gives the `UNIQUE` on
/// `metadata_webhooks.name`.
fn unique_name(constraint: &str, value: Option<&str>) -> Option<String> {
    if constraint != "metadata_webhooks_name_key" {
        return None;
    }
    Some(value.map_or_else(
        || "a webhook with that name already exists".to_owned(),
        |name| format!("a webhook named `{name}` already exists"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_name_says_which_webhook_already_exists() {
        let err = kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_webhooks_name_key".to_owned()),
            detail: Some("Key (name)=(posts-hook) already exists.".to_owned()),
        };

        let rendered = render(err);

        assert_eq!(rendered.code(), Code::DbConflict);
        assert_eq!(
            rendered.summary(),
            "a webhook named `posts-hook` already exists"
        );
    }

    #[test]
    fn another_constraint_keeps_the_generic_message() {
        let err = kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_webhooks_pkey".to_owned()),
            detail: None,
        };

        let rendered = render(err);

        assert!(
            rendered.summary().contains("metadata_webhooks_pkey"),
            "{}",
            rendered.summary()
        );
    }
}
