//! JSON:API errors for `/api/orgs/*`, mapped like the metadata plane.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kernel::validation::{DbFailure, ErrorDocument, JsonApiError, codes, map_db_failure};

use crate::http::{JsonApiRespond, validation_errors_response};

#[derive(Debug, thiserror::Error)]
pub(crate) enum OrgError {
    #[error("{0}")]
    BadRequest(String),

    #[error("{0}")]
    Forbidden(String),

    #[error("{0} not found")]
    NotFound(String),

    #[error("database error: {0}")]
    Database(#[from] kernel::db::Error),

    #[error("{0}")]
    Internal(String),

    /// Aggregated field violations, rendered as `422` with per-field pointers.
    #[error(transparent)]
    Validation(#[from] kernel::validation::ValidationErrors),
}

impl IntoResponse for OrgError {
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

impl OrgError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            Self::BadRequest(detail) => simple(
                StatusCode::BAD_REQUEST,
                codes::VALIDATION_ERROR,
                "Validation Error",
                detail,
            ),
            Self::Forbidden(detail) => {
                simple(StatusCode::FORBIDDEN, codes::FORBIDDEN, "Forbidden", detail)
            }
            Self::NotFound(what) => simple(
                StatusCode::NOT_FOUND,
                codes::NOT_FOUND,
                "Not Found",
                format!("{what} not found"),
            ),
            Self::Database(ref err) => {
                log_database_error(err);
                mapped_db(&db_failure(err))
            }
            Self::Internal(ref detail) => {
                tracing::error!(error = %detail, "orgs handler error");
                mapped_db(&DbFailure::Internal)
            }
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

fn log_database_error(err: &kernel::db::Error) {
    if matches!(db_failure(err), DbFailure::Internal) {
        tracing::error!(error = %err, "orgs unhandled database error");
    }
}

impl crate::telemetry::HandlerErrorCode for OrgError {
    fn error_code(&self) -> &'static str {
        match self {
            Self::Forbidden(_) => codes::FORBIDDEN,
            Self::NotFound(_) => codes::NOT_FOUND,
            Self::Database(err) => db_failure(err).code(),
            Self::Internal(_) => codes::INTERNAL_ERROR,
            Self::BadRequest(_) | Self::Validation(_) => codes::VALIDATION_ERROR,
        }
    }
}
