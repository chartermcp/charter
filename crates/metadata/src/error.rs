use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use sqlx::error::ErrorKind;

/// Errors surfaced by metadata handlers. Every variant maps to a deterministic
/// status code and JSON envelope so clients have a stable contract.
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

#[derive(Serialize)]
struct Body {
    error: &'static str,
    message: String,
}

impl ApiError {
    fn parts(&self) -> (StatusCode, &'static str, String) {
        match self {
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found", self.to_string()),
            ApiError::Conflict(msg) => (StatusCode::CONFLICT, "conflict", msg.clone()),
            ApiError::BadRequest(msg) => (StatusCode::BAD_REQUEST, "bad_request", msg.clone()),
            ApiError::Database(err) => match err.as_database_error() {
                Some(db_err) if db_err.kind() == ErrorKind::UniqueViolation => (
                    StatusCode::CONFLICT,
                    "conflict",
                    db_err.message().to_string(),
                ),
                Some(db_err) if db_err.kind() == ErrorKind::ForeignKeyViolation => (
                    StatusCode::BAD_REQUEST,
                    "foreign_key_violation",
                    db_err.message().to_string(),
                ),
                _ => {
                    tracing::error!(error = %err, "database error");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        "an internal error occurred".to_string(),
                    )
                }
            },
            ApiError::Json(err) => {
                tracing::error!(error = %err, "json serialization error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "an internal error occurred".to_string(),
                )
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error, message) = self.parts();
        (status, Json(Body { error, message })).into_response()
    }
}
