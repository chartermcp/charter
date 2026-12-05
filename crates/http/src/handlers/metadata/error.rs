//! JSON:API error type for the `/registry` registry handlers.
//!
//! Distinct from the records plane's `ServiceError`
//! (`database::v1::ResourceService`), which `handlers::records` maps separately —
//! though both render database failures through [`kernel::validation::map_db_failure`].

use crate::http::{JsonApiRespond, validation_errors_response};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kernel::validation::{DbFailure, ErrorDocument, JsonApiError, codes, map_db_failure};

#[derive(Debug, thiserror::Error)]
pub(crate) enum MetadataError {
    #[error("resource not found")]
    NotFound,

    /// A field definition still has resource bindings — refuse the mutation
    /// (a type change) or the delete until the caller detaches them.
    #[error("field is bound to {count} resource(s); detach it first")]
    Bound { count: u64 },

    #[error("database error: {0}")]
    Database(#[from] database::db::Error),

    /// jsonb translation failure building a repository input. Logged, not returned.
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    /// Rendered as a `422` multi-error envelope, one `source.pointer` per rule.
    #[error(transparent)]
    Validation(#[from] kernel::validation::ValidationErrors),
}

/// Lossless mapping from `database::registry::RegistryError`, which is shaped 1:1 with
/// this type so JSON:API rendering stays identical either way.
impl From<database::registry::RegistryError> for MetadataError {
    fn from(err: database::registry::RegistryError) -> Self {
        match err {
            database::registry::RegistryError::NotFound => Self::NotFound,
            database::registry::RegistryError::Bound { count } => Self::Bound { count },
            database::registry::RegistryError::Validation(errors) => Self::Validation(errors),
            database::registry::RegistryError::Database(err) => Self::Database(err),
            database::registry::RegistryError::Json(err) => Self::Json(err),
        }
    }
}

impl IntoResponse for MetadataError {
    fn into_response(self) -> Response {
        if let Self::Validation(errors) = self {
            return validation_errors_response(errors);
        }

        let (status, error) = self.into_jsonapi_error();
        ErrorDocument { errors: vec![error] }.into_response_with(status)
    }
}

impl MetadataError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            Self::NotFound => simple(StatusCode::NOT_FOUND, codes::NOT_FOUND, "Not Found", self.to_string()),
            Self::Bound { .. } => simple(StatusCode::CONFLICT, codes::BOUND, "Conflict", self.to_string()),
            Self::Database(ref err) => {
                log_database_error(err);
                mapped_db(&db_failure(err))
            }
            Self::Json(ref err) => {
                tracing::error!(error = %err, "json serialization error");
                mapped_db(&DbFailure::Internal)
            }
            // Handled above by the multi-error envelope; unreachable in practice.
            Self::Validation(errors) => simple(
                StatusCode::UNPROCESSABLE_ENTITY,
                codes::VALIDATION_ERROR,
                "Validation Error",
                errors.to_string(),
            ),
        }
    }
}

fn status_code(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

fn mapped_db(failure: &DbFailure<'_>) -> (StatusCode, JsonApiError) {
    let (code, error) = map_db_failure(failure);
    (status_code(code), error)
}

fn simple(status: StatusCode, code: &'static str, title: &'static str, detail: String) -> (StatusCode, JsonApiError) {
    (
        status,
        JsonApiError {
            status: status.as_u16().to_string(),
            code,
            title,
            detail,
            source: None,
        },
    )
}

/// Describe a [`database::db::Error`] for the shared mapper. `database::db::Error` is the Postgres
/// `kernel`'s error; the data plane converts its own `database::db::DatabaseError` the
/// same way.
fn db_failure(err: &database::db::Error) -> DbFailure<'_> {
    match err {
        database::db::Error::UniqueViolation { constraint, detail } => DbFailure::Unique {
            constraint: constraint.as_deref(),
            detail: detail.as_deref(),
        },
        database::db::Error::ForeignKeyViolation { constraint, detail } => DbFailure::ForeignKey {
            constraint: constraint.as_deref(),
            detail: detail.as_deref(),
        },
        database::db::Error::NotNullViolation { column } => DbFailure::NotNull {
            column: column.as_deref(),
        },
        database::db::Error::CheckViolation { constraint } => DbFailure::Check {
            constraint: constraint.as_deref(),
        },
        database::db::Error::ReservedTableName(name) => DbFailure::ReservedName(name),
        database::db::Error::UnsupportedScheme(_)
        | database::db::Error::InvalidJsonKey(_)
        | database::db::Error::Sqlx(_)
        | database::db::Error::Internal(_) => DbFailure::Internal,
    }
}

/// Only the unclassified failures are logged: a constraint violation is the
/// caller's problem and is already reported to them.
fn log_database_error(err: &database::db::Error) {
    if !matches!(db_failure(err), DbFailure::Internal) {
        return;
    }
    if undefined_table_code(err) {
        tracing::error!(
            error = %err,
            "undefined_table; schema may have been dropped — restart `charter serve` (without --no-schema-init) to re-run migrations"
        );
    } else {
        tracing::error!(error = %err, "unhandled database error");
    }
}

/// True iff `err` wraps a Postgres `42P01 undefined_table` error — the raw
/// SQLSTATE code, since `db`'s classifier doesn't lift this into a variant.
fn undefined_table_code(err: &database::db::Error) -> bool {
    let database::db::Error::Sqlx(sqlx_err) = err else {
        return false;
    };
    sqlx_err
        .as_database_error()
        .is_some_and(|e| e.code().as_deref() == Some("42P01"))
}

impl crate::telemetry::HandlerErrorCode for MetadataError {
    fn error_code(&self) -> &'static str {
        match self {
            Self::NotFound => codes::NOT_FOUND,
            Self::Bound { .. } => codes::BOUND,
            Self::Database(err) => db_failure(err).code(),
            Self::Json(_) => codes::INTERNAL_ERROR,
            Self::Validation(_) => codes::VALIDATION_ERROR,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MetadataError, db_failure};
    use crate::telemetry::HandlerErrorCode;
    use kernel::testing::TestResponse;
    use kernel::validation::{DbFailure, codes, map_db_failure};

    /// Every variant's span tag must be the code the caller sees, or a
    /// dashboard filtered on one won't find the other.
    #[test]
    fn the_span_code_matches_the_rendered_code() {
        let cases = [
            MetadataError::NotFound,
            MetadataError::Bound { count: 2 },
            MetadataError::Database(database::db::Error::UniqueViolation {
                constraint: None,
                detail: None,
            }),
            MetadataError::Database(database::db::Error::ForeignKeyViolation {
                constraint: None,
                detail: None,
            }),
            MetadataError::Database(database::db::Error::NotNullViolation { column: None }),
            MetadataError::Database(database::db::Error::CheckViolation { constraint: None }),
            MetadataError::Database(database::db::Error::ReservedTableName("metadata_x".to_owned())),
            MetadataError::Database(database::db::Error::Internal("boom".to_owned())),
        ];
        for case in cases {
            let span_code = case.error_code();
            let (_, error) = case.into_jsonapi_error();
            assert_eq!(span_code, error.code);
        }
    }

    #[test]
    fn a_unique_violation_is_a_409_conflict() {
        let err = MetadataError::Database(database::db::Error::UniqueViolation {
            constraint: Some("metadata_resources_name_key".to_owned()),
            detail: Some("Key (name)=(posts) already exists.".to_owned()),
        });
        let (status, error) = err.into_jsonapi_error();
        TestResponse::from_error(status.as_u16(), &error)
            .assert_conflict()
            .assert_error_code(codes::CONFLICT)
            .assert_json_path("errors.0.detail", "the value for `name` is already in use")
            .assert_json_path_where("errors.0.detail", |detail: String| !detail.contains("posts"));
    }

    #[test]
    fn a_foreign_key_violation_is_a_422_not_a_400() {
        let err = MetadataError::Database(database::db::Error::ForeignKeyViolation {
            constraint: None,
            detail: Some(
                r#"Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table "resources"."#
                    .to_owned(),
            ),
        });
        let (status, error) = err.into_jsonapi_error();
        TestResponse::from_error(status.as_u16(), &error)
            .assert_unprocessable()
            .assert_error_code(codes::FOREIGN_KEY_VIOLATION);
    }

    #[test]
    fn an_unclassified_failure_reveals_nothing() {
        let err = MetadataError::Database(database::db::Error::Internal("table widgets is gone".to_owned()));
        let (status, error) = err.into_jsonapi_error();
        TestResponse::from_error(status.as_u16(), &error)
            .assert_internal_server_error()
            .assert_error_code(codes::INTERNAL_ERROR)
            .assert_json_path("errors.0.detail", "an internal error occurred");
    }

    #[test]
    fn the_registry_plane_and_the_shared_mapper_agree_on_reserved_names() {
        let err = database::db::Error::ReservedTableName("metadata_users".to_owned());
        let (_, direct) = map_db_failure(&DbFailure::ReservedName("metadata_users"));
        let (_, via_plane) = map_db_failure(&db_failure(&err));
        assert_eq!(direct.code, via_plane.code);
        assert_eq!(direct.detail, via_plane.detail);
    }
}
