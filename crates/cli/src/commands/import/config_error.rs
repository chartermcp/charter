//! Maps a [`kernel::registry_config::Error`] from import apply or prune onto
//! the same CLI codes the registry commands already use.

use kernel::registry::RegistryError;
use kernel::registry_config::Error;
use kernel::validation::{FieldError, ValidationErrors};

use crate::error::{CliError, Code};
use crate::registry_errors::{render_database_error, render_registry_error};

/// Maps a registry-config failure from `charter import`.
///
/// `summary` is the headline for a file that could not be read or parsed.
/// Database and validation failures use the registry command codes and `fields`.
pub(super) fn render_config_error(err: Error, summary: impl Into<String>) -> CliError {
    let summary = summary.into();
    match err {
        err @ (Error::Io(_)
        | Error::YamlUnsupported { .. }
        | Error::Toml(_)
        | Error::TomlSerialize(_)) => {
            CliError::new(Code::ConfigInvalidFile, summary).with_detail(err.to_string())
        }
        Error::Json(err) => render_registry_error(RegistryError::Json(err), "configuration", None),
        err @ (Error::UnknownResource(_) | Error::UnknownField(_)) => undeclared(err.to_string()),
        err @ (Error::UnknownFieldType(_) | Error::UnknownAction(_)) => {
            CliError::new(Code::DbQueryFailed, err.to_string())
        }
        err @ Error::DanglingForeignKey { .. } => {
            CliError::new(Code::DbForeignKeyViolation, err.to_string())
                .with_step("Create the referenced record first, then re-run.")
        }
        Error::Db(err) => render_database_error(err, None),
        // `Store::import` returns a raw `sqlx::Error`. Classify it the same way
        // `kernel::db::Error` does, so a unique violation stays `db.conflict`.
        Error::Sqlx(err) => render_database_error(kernel::db::Error::from(err), None),
        Error::Validation {
            kind, name, source, ..
        } => render_registry_error(RegistryError::Validation(source), kind, None).with_detail(name),
        Error::WebhookRetryConfig {
            webhook,
            field,
            message,
        } => render_registry_error(
            RegistryError::Validation(ValidationErrors {
                errors: vec![FieldError {
                    field: field.to_owned(),
                    // Same rule code the webhook HTTP handler reports.
                    code: "out_of_range",
                    message,
                }],
            }),
            "webhook",
            None,
        )
        .with_detail(format!("webhook `{webhook}`")),
        Error::UndeclaredReferences(err) => undeclared(err.details),
        Error::FieldStillBound { name, count } => {
            render_registry_error(RegistryError::Bound { count }, "field", None)
                .with_detail(format!("field `{name}`"))
        }
    }
}

fn undeclared(detail: impl Into<String>) -> CliError {
    CliError::new(
        Code::ImportUndeclaredResource,
        "the file does not declare every resource it references",
    )
    .with_detail(detail)
    .with_step("Add a `[[resources]]` entry for each name above, or drop the reference.")
}

#[cfg(test)]
mod tests {
    use kernel::registry_config::Error;
    use kernel::validation::{FieldError, ValidationErrors};

    use super::render_config_error;
    use crate::error::Code;

    fn field(name: &str, code: &'static str, message: &str) -> FieldError {
        FieldError {
            field: name.to_owned(),
            code,
            message: message.to_owned(),
        }
    }

    #[test]
    fn a_validation_failure_keeps_fields_and_is_not_an_invalid_file() {
        let err = Error::Validation {
            kind: "resource",
            name: "Posts".to_owned(),
            details: "name (invalid_identifier): contains invalid character `P`".to_owned(),
            source: ValidationErrors {
                errors: vec![field(
                    "name",
                    "invalid_identifier",
                    "contains invalid character `P`",
                )],
            },
        };

        let rendered = render_config_error(err, "could not apply the configuration");

        assert_ne!(rendered.code(), Code::ConfigInvalidFile);
        assert_eq!(rendered.code(), Code::RegistryInvalid);
        assert_eq!(rendered.code().exit(), Code::RegistryInvalid.exit());
        assert_ne!(rendered.code().exit(), 5);
        assert_eq!(rendered.summary(), "invalid resource");
        assert_eq!(rendered.detail(), Some("Posts"));
        assert_eq!(rendered.fields().len(), 1);
        assert_eq!(rendered.fields()[0].field, "name");
        assert_eq!(rendered.fields()[0].code, "invalid_identifier");
        assert_eq!(
            rendered.fields()[0].message,
            "contains invalid character `P`"
        );
    }

    #[test]
    fn a_unique_violation_is_a_conflict_not_an_invalid_file() {
        let err = Error::Db(kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_resources_name_key".to_owned()),
            detail: Some("Key (name)=(posts) already exists.".to_owned()),
        });

        let rendered = render_config_error(err, "could not apply the configuration");

        assert_ne!(rendered.code(), Code::ConfigInvalidFile);
        assert_eq!(rendered.code(), Code::DbConflict);
        assert_eq!(rendered.code().exit(), 4);
        assert_eq!(
            rendered.summary(),
            "a record with `posts` already exists (constraint `metadata_resources_name_key`)"
        );
    }

    #[test]
    fn a_sqlx_failure_is_a_query_failure_not_an_invalid_file() {
        let err = Error::Sqlx(sqlx::Error::RowNotFound);

        let rendered = render_config_error(err, "could not prune rows missing from the file");

        assert_ne!(rendered.code(), Code::ConfigInvalidFile);
        assert_eq!(rendered.code(), Code::DbQueryFailed);
        assert_eq!(rendered.code().exit(), 1);
        assert_ne!(rendered.code().exit(), 5);
    }

    #[test]
    fn a_sqlx_unique_violation_is_classified_as_a_conflict() {
        let err = Error::Sqlx(sqlx_error_with_kind(
            sqlx::error::ErrorKind::UniqueViolation,
        ));

        let rendered = render_config_error(err, "could not apply the configuration");

        assert_ne!(rendered.code(), Code::ConfigInvalidFile);
        assert_eq!(rendered.code(), Code::DbConflict);
        assert_eq!(rendered.code().exit(), 4);
        assert_eq!(rendered.summary(), "a duplicate value already exists");
    }

    #[test]
    fn a_toml_parse_failure_stays_an_invalid_file() {
        let err = kernel::registry_config::from_toml("this is not = toml [")
            .expect_err("broken toml must fail to parse");

        let rendered = render_config_error(err, "could not apply the configuration");

        assert_eq!(rendered.code(), Code::ConfigInvalidFile);
        assert_eq!(rendered.code().exit(), 5);
        assert_eq!(rendered.summary(), "could not apply the configuration");
        assert!(rendered.detail().is_some());
    }

    /// Stand-in for `PgDatabaseError`, which only exists after a Postgres round trip.
    #[derive(Debug)]
    struct FakeDbError {
        kind: sqlx::error::ErrorKind,
    }

    impl std::fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("fake db error")
        }
    }

    impl std::error::Error for FakeDbError {}

    impl sqlx::error::DatabaseError for FakeDbError {
        fn message(&self) -> &'static str {
            "fake db error"
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> sqlx::error::ErrorKind {
            // `ErrorKind` is `#[non_exhaustive]` and not `Copy`.
            match self.kind {
                sqlx::error::ErrorKind::UniqueViolation => sqlx::error::ErrorKind::UniqueViolation,
                sqlx::error::ErrorKind::ForeignKeyViolation => {
                    sqlx::error::ErrorKind::ForeignKeyViolation
                }
                sqlx::error::ErrorKind::NotNullViolation => {
                    sqlx::error::ErrorKind::NotNullViolation
                }
                sqlx::error::ErrorKind::CheckViolation => sqlx::error::ErrorKind::CheckViolation,
                sqlx::error::ErrorKind::ExclusionViolation => {
                    sqlx::error::ErrorKind::ExclusionViolation
                }
                sqlx::error::ErrorKind::Other | _ => sqlx::error::ErrorKind::Other,
            }
        }
    }

    fn sqlx_error_with_kind(kind: sqlx::error::ErrorKind) -> sqlx::Error {
        sqlx::Error::Database(Box::new(FakeDbError { kind }))
    }
}
