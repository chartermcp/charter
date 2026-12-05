//! Constraint messages for `charter users`.

use crate::error::CliError;

/// Render a database error, naming a duplicate email when that constraint fired.
pub(super) fn render(err: database::db::Error) -> CliError {
    crate::registry_errors::render_database_error(err, Some(&unique_email))
}

/// `metadata_users_email_key` is the name Postgres gives the unique email index.
fn unique_email(constraint: &str, value: Option<&str>) -> Option<String> {
    if constraint != "metadata_users_email_key" {
        return None;
    }
    Some(value.map_or_else(
        || "a user with that email already exists".to_owned(),
        |email| format!("a user with email `{email}` already exists"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_email_says_which_address_already_exists() {
        let err = database::db::Error::UniqueViolation {
            constraint: Some("metadata_users_email_key".to_owned()),
            detail: Some("Key (email)=(jane@example.com) already exists.".to_owned()),
        };

        let rendered = render(err);

        assert_eq!(rendered.code(), crate::Code::DbConflict);
        assert_eq!(
            rendered.summary(),
            "a user with email `jane@example.com` already exists"
        );
    }
}
