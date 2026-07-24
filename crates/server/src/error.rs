//! The HTTP-facing error type: maps handler/middleware failures to responses.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// Small, HTTP-shaped error enum for handlers/middleware.
///
/// Deliberately not a large enum mirroring every `db` error variant —
/// callers that need to distinguish cases (e.g. a unique violation → 409)
/// should match on the source error before converting.
pub enum ApiError {
    Unauthorized,
    Forbidden,
    NotFound,
    Database(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => {
                (StatusCode::UNAUTHORIZED, "invalid authorization").into_response()
            }
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden").into_response(),
            Self::NotFound => (StatusCode::NOT_FOUND, "resource not found").into_response(),
            Self::Database(detail) => {
                tracing::error!(%detail, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
            }
        }
    }
}

impl From<db::DatabaseError> for ApiError {
    fn from(err: db::DatabaseError) -> Self {
        tracing::error!(error = %err, "database error");
        Self::Database(err.to_string())
    }
}

impl From<db::Error> for ApiError {
    fn from(err: db::Error) -> Self {
        tracing::error!(error = %err, "database error");
        Self::Database(err.to_string())
    }
}
