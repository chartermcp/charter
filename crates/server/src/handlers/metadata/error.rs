//! JSON:API error type for the `/registry` registry handlers.
//!
//! Distinct from the records plane's `ServiceError`
//! (`kernel::v1::ResourceService`), which `handlers::records` maps separately —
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
    Database(#[from] kernel::db::Error),

    /// jsonb translation failure building a repository input. Logged, not returned.
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    /// Rendered as a `422` multi-error envelope, one `source.pointer` per rule.
    #[error(transparent)]
    Validation(#[from] kernel::validation::ValidationErrors),
}

/// Lossless mapping from `kernel::registry::RegistryError`, which is shaped 1:1 with
/// this type so JSON:API rendering stays identical either way.
impl From<kernel::registry::RegistryError> for MetadataError {
    fn from(err: kernel::registry::RegistryError) -> Self {
        match err {
            kernel::registry::RegistryError::NotFound => Self::NotFound,
            kernel::registry::RegistryError::Bound { count } => Self::Bound { count },
            kernel::registry::RegistryError::Validation(errors) => Self::Validation(errors),
            kernel::registry::RegistryError::Database(err) => Self::Database(err),
            kernel::registry::RegistryError::Json(err) => Self::Json(err),
        }
    }
}

impl IntoResponse for MetadataError {
    fn into_response(self) -> Response {
        if let Self::Validation(errors) = self {
            return validation_errors_response(errors);
        }

        let (status, error) = self.into_jsonapi_error();
        ErrorDocument {
            errors: vec![error],
        }
        .into_response_with(status)
    }
}

impl MetadataError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            Self::NotFound => simple(
                StatusCode::NOT_FOUND,
                codes::NOT_FOUND,
                "Not Found",
                self.to_string(),
            ),
            Self::Bound { .. } => simple(
                StatusCode::CONFLICT,
                codes::BOUND,
                "Conflict",
                self.to_string(),
            ),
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

fn simple(
    status: StatusCode,
    code: &'static str,
    title: &'static str,
    detail: String,
) -> (StatusCode, JsonApiError) {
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

/// Describe a [`kernel::db::Error`] for the shared mapper. `kernel::db::Error` is the Postgres
/// `kernel`'s error; the data plane converts its own `kernel::db::DatabaseError` the
/// same way.
fn db_failure(err: &kernel::db::Error) -> DbFailure<'_> {
    match err {
        kernel::db::Error::UniqueViolation { constraint, detail } => DbFailure::Unique {
            constraint: constraint.as_deref(),
            detail: detail.as_deref(),
        },
        kernel::db::Error::ForeignKeyViolation { constraint, detail } => DbFailure::ForeignKey {
            constraint: constraint.as_deref(),
            detail: detail.as_deref(),
        },
        kernel::db::Error::NotNullViolation { column } => DbFailure::NotNull {
            column: column.as_deref(),
        },
        kernel::db::Error::CheckViolation { constraint } => DbFailure::Check {
            constraint: constraint.as_deref(),
        },
        kernel::db::Error::ReservedTableName(name) => DbFailure::ReservedName(name),
        kernel::db::Error::UnsupportedScheme(_)
        | kernel::db::Error::InvalidJsonKey(_)
        | kernel::db::Error::Sqlx(_)
        | kernel::db::Error::Internal(_) => DbFailure::Internal,
    }
}

/// Only the unclassified failures are logged: a constraint violation is the
/// caller's problem and is already reported to them.
fn log_database_error(err: &kernel::db::Error) {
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
fn undefined_table_code(err: &kernel::db::Error) -> bool {
    let kernel::db::Error::Sqlx(sqlx_err) = err else {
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
    use kernel::validation::{DbFailure, codes, map_db_failure};

    /// Every variant's span tag must be the code the caller sees, or a
    /// dashboard filtered on one won't find the other.
    #[test]
    fn the_span_code_matches_the_rendered_code() {
        let cases = [
            MetadataError::NotFound,
            MetadataError::Bound { count: 2 },
            MetadataError::Database(kernel::db::Error::UniqueViolation {
                constraint: None,
                detail: None,
            }),
            MetadataError::Database(kernel::db::Error::ForeignKeyViolation {
                constraint: None,
                detail: None,
            }),
            MetadataError::Database(kernel::db::Error::NotNullViolation { column: None }),
            MetadataError::Database(kernel::db::Error::CheckViolation { constraint: None }),
            MetadataError::Database(kernel::db::Error::ReservedTableName(
                "metadata_x".to_owned(),
            )),
            MetadataError::Database(kernel::db::Error::Internal("boom".to_owned())),
        ];
        for case in cases {
            let span_code = case.error_code();
            let (_, error) = case.into_jsonapi_error();
            assert_eq!(span_code, error.code);
        }
    }

    #[test]
    fn a_unique_violation_is_a_409_conflict() {
        let err = MetadataError::Database(kernel::db::Error::UniqueViolation {
            constraint: Some("metadata_resources_name_key".to_owned()),
            detail: Some("Key (name)=(posts) already exists.".to_owned()),
        });
        let (status, error) = err.into_jsonapi_error();
        assert_eq!(status, 409);
        assert_eq!(error.code, codes::CONFLICT);
        assert_eq!(error.detail, "the value for `name` is already in use");
        assert!(
            !error.detail.contains("posts"),
            "the conflicting value must stay server-side: {}",
            error.detail
        );
    }

    #[test]
    fn a_foreign_key_violation_is_a_422_not_a_400() {
        let err = MetadataError::Database(kernel::db::Error::ForeignKeyViolation {
            constraint: None,
            detail: Some(
                r#"Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table "resources"."#
                    .to_owned(),
            ),
        });
        let (status, error) = err.into_jsonapi_error();
        assert_eq!(status, 422);
        assert_eq!(error.code, codes::FOREIGN_KEY_VIOLATION);
    }

    #[test]
    fn an_unclassified_failure_reveals_nothing() {
        let err = MetadataError::Database(kernel::db::Error::Internal(
            "table widgets is gone".to_owned(),
        ));
        let (status, error) = err.into_jsonapi_error();
        assert_eq!(status, 500);
        assert_eq!(error.code, codes::INTERNAL_ERROR);
        assert_eq!(error.detail, "an internal error occurred");
    }

    #[test]
    fn the_registry_plane_and_the_shared_mapper_agree_on_reserved_names() {
        let err = kernel::db::Error::ReservedTableName("metadata_users".to_owned());
        let (_, direct) = map_db_failure(&DbFailure::ReservedName("metadata_users"));
        let (_, via_plane) = map_db_failure(&db_failure(&err));
        assert_eq!(direct.code, via_plane.code);
        assert_eq!(direct.detail, via_plane.detail);
    }
}
