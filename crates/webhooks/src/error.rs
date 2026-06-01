//! Errors surfaced by the webhook handlers, mapped to JSON:API error
//! documents via the shared [`validation`] envelope.
//!
//! This is a compact mapping over `db`'s structured constraint variants — it
//! does not parse the Postgres `DETAIL` line the way `metadata`'s richer
//! mapper does. The bounded context owns just what its endpoints can hit.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use validation::ErrorDocument;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("webhook not found")]
    NotFound,

    #[error(transparent)]
    Database(#[from] db::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, title, detail) = self.parts();
        ErrorDocument::single(status, code, title, detail).into_response_with(status)
    }
}

impl Error {
    fn parts(self) -> (StatusCode, &'static str, &'static str, String) {
        match self {
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "Not Found",
                "webhook not found".to_owned(),
            ),
            Self::Database(err) => map_database_error(err),
            Self::Json(err) => {
                tracing::error!(error = %err, "json serialization error");
                internal()
            }
        }
    }
}

fn map_database_error(err: db::Error) -> (StatusCode, &'static str, &'static str, String) {
    match err {
        db::Error::UniqueViolation { .. } => (
            StatusCode::CONFLICT,
            "conflict",
            "Conflict",
            "a webhook with the same unique value already exists".to_owned(),
        ),
        db::Error::ForeignKeyViolation { .. } => (
            StatusCode::BAD_REQUEST,
            "foreign_key_violation",
            "Bad Request",
            "a referenced record does not exist".to_owned(),
        ),
        db::Error::NotNullViolation { column } => {
            let column = column.as_deref().unwrap_or("(unknown)");
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "missing_field",
                "Validation Error",
                format!("`{column}` is required"),
            )
        }
        db::Error::CheckViolation { constraint } => {
            let constraint = constraint.as_deref().unwrap_or("(unknown)");
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "check_violation",
                "Validation Error",
                format!("value violates check constraint `{constraint}`"),
            )
        }
        other @ (db::Error::EnvMissing(_) | db::Error::InvalidJsonKey(_) | db::Error::Sqlx(_)) => {
            tracing::error!(error = %other, "unhandled database error");
            internal()
        }
    }
}

fn internal() -> (StatusCode, &'static str, &'static str, String) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Internal Server Error",
        "an internal error occurred".to_owned(),
    )
}
