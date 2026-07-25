//! JSON:API error type for the `/api/auth/*` handlers.
//!
//! The auth subset of the former `api::ApiError`. The auth surface uses
//! **uppercase** `code` values (`INVALID_CREDENTIALS`, `SESSION_EXPIRED`, ...),
//! distinct from the registry plane's lowercase codes, so the wire contract
//! matches the `api` crate's `/api/auth/*` responses exactly.
//!
//! Distinct from [`crate::error::ApiError`] (records plane, plain-text bodies)
//! and [`crate::handlers::metadata::error::MetadataError`] (registry plane,
//! lowercase codes).

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use validation::{ErrorDocument, JsonApiError};

#[derive(Debug, thiserror::Error)]
pub(crate) enum AuthError {
    /// 400 on the auth plane (uppercase `BAD_REQUEST`).
    #[error("{0}")]
    BadRequest(String),

    /// Malformed/empty/shape-invalid JSON request body. Rendered as `400
    /// INVALID_JSON` (uppercase) so the auth plane matches the `api` crate's
    /// `JsonBody` contract rather than axum's default text/plain rejection.
    #[error("{0}")]
    InvalidJson(String),

    /// 403 on the auth plane (uppercase `FORBIDDEN`).
    #[error("forbidden")]
    Forbidden,

    /// Wrong email/password (or any other credential mismatch). Deliberately
    /// undifferentiated so callers can't enumerate accounts.
    #[error("invalid credentials")]
    InvalidCredentials,

    /// Session (or api-key) is missing/expired.
    #[error("session not found or expired")]
    SessionExpired,

    /// No usable credential was presented at all.
    #[error("not signed in")]
    Unauthenticated,

    /// Brute-force protection tripped. The `Retry-After` header on the response
    /// carries `retry_after_secs`.
    #[error("too many failed attempts; retry in {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },

    /// One or more business-rule violations (e.g. password policy) reported
    /// together. Rendered as a `422` via the shared multi-error envelope so
    /// every failed rule carries its own `source.pointer`.
    #[error(transparent)]
    Validation(#[from] validation::ValidationErrors),

    /// Password hashing/verification failed unexpectedly. Logged; body is the
    /// generic 500.
    #[error("password hashing failed")]
    Password,

    /// Database failure. Details are logged, not returned.
    #[error("database error: {0}")]
    Database(#[from] db::Error),
}

impl From<argon2::password_hash::Error> for AuthError {
    fn from(err: argon2::password_hash::Error) -> Self {
        tracing::error!(error = %err, "argon2 password hashing/verification failed");
        Self::Password
    }
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        // Multi-error rule failures (e.g. password policy) are emitted by the
        // shared validation envelope so every failed rule is reported at once.
        if let Self::Validation(errors) = self {
            return errors.into_response();
        }

        // Capture the retry hint before `self` is consumed by the match.
        let retry_after = if let Self::RateLimited { retry_after_secs } = &self {
            Some(*retry_after_secs)
        } else {
            None
        };

        let (status, error) = self.into_jsonapi_error();
        let mut response = ErrorDocument {
            errors: vec![error],
        }
        .into_response_with(status);

        if let Some(secs) = retry_after
            && let Ok(value) = HeaderValue::from_str(&secs.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

impl AuthError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            Self::BadRequest(msg) => {
                simple(StatusCode::BAD_REQUEST, "BAD_REQUEST", "Bad Request", msg)
            }
            Self::InvalidJson(msg) => {
                simple(StatusCode::BAD_REQUEST, "INVALID_JSON", "Invalid JSON", msg)
            }
            Self::Forbidden => simple(
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Forbidden",
                self.to_string(),
            ),
            Self::InvalidCredentials => simple(
                StatusCode::UNAUTHORIZED,
                "INVALID_CREDENTIALS",
                "Invalid Credentials",
                self.to_string(),
            ),
            Self::SessionExpired => simple(
                StatusCode::UNAUTHORIZED,
                "SESSION_EXPIRED",
                "Session Expired",
                self.to_string(),
            ),
            Self::Unauthenticated => simple(
                StatusCode::UNAUTHORIZED,
                "UNAUTHENTICATED",
                "Unauthenticated",
                self.to_string(),
            ),
            Self::RateLimited { .. } => simple(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                "Too Many Requests",
                self.to_string(),
            ),
            // Rendered directly via `ValidationErrors::into_response` in
            // `into_response` above; this arm only keeps the match exhaustive.
            Self::Validation(ref errors) => simple(
                StatusCode::UNPROCESSABLE_ENTITY,
                "VALIDATION_ERROR",
                "Validation Error",
                errors.to_string(),
            ),
            Self::Password => {
                tracing::error!("auth handler internal error (password hashing)");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
            Self::Database(ref err) => {
                tracing::error!(error = %err, "auth handler database error");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
        }
    }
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

/// A single 422 email error, matching the `api` crate's anti-enumeration
/// contract: an invalid-format address and an already-registered one are
/// byte-identical, so callers can't probe which accounts exist.
pub(crate) fn email_rejected() -> AuthError {
    AuthError::Validation(validation::ValidationErrors {
        errors: vec![validation::FieldError {
            field: "email".to_owned(),
            code: "invalid_email",
            message: "must be a valid email address".to_owned(),
        }],
    })
}
