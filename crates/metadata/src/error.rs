use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sqlx::error::ErrorKind;
use validation::ErrorDocument;

/// Errors surfaced by metadata handlers. Every variant maps to a JSON:API
/// error document with a deterministic status code so clients have a stable
/// contract.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("resource not found")]
    NotFound,

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    BadRequest(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl ApiError {
    fn parts(&self) -> (StatusCode, &'static str, &'static str, String) {
        match self {
            ApiError::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "Not Found",
                self.to_string(),
            ),
            ApiError::Conflict(msg) => (StatusCode::CONFLICT, "conflict", "Conflict", msg.clone()),
            ApiError::BadRequest(msg) => (
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Bad Request",
                msg.clone(),
            ),
            ApiError::Database(err) => match err.as_database_error() {
                Some(db_err) if db_err.kind() == ErrorKind::UniqueViolation => (
                    StatusCode::CONFLICT,
                    "conflict",
                    "Conflict",
                    db_err.message().to_string(),
                ),
                Some(db_err) if db_err.kind() == ErrorKind::ForeignKeyViolation => (
                    StatusCode::BAD_REQUEST,
                    "foreign_key_violation",
                    "Bad Request",
                    db_err.message().to_string(),
                ),
                _ => {
                    tracing::error!(error = %err, "database error");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        "Internal Server Error",
                        "an internal error occurred".to_string(),
                    )
                }
            },
            ApiError::Json(err) => {
                tracing::error!(error = %err, "json serialization error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_string(),
                )
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, title, detail) = self.parts();
        ErrorDocument::single(status, code, title, detail).into_response_with(status)
    }
}
