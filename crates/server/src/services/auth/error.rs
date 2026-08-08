//! JSON:API error type for the `/api/auth/*` handlers. Uses **uppercase**
//! `code` values (`INVALID_CREDENTIALS`, `SESSION_EXPIRED`, ...), distinct
//! from the registry plane's lowercase codes.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use validation::{ErrorDocument, JsonApiError};

#[derive(Debug, thiserror::Error)]
pub(crate) enum AuthError {
    #[error("{0}")]
    BadRequest(String),

    /// Malformed JSON body, rendered as `400 INVALID_JSON` with a structured
    /// JSON:API body instead of axum's default text/plain rejection.
    #[error("{0}")]
    InvalidJson(String),

    #[error("forbidden")]
    Forbidden,

    /// Deliberately undifferentiated so callers can't enumerate accounts.
    #[error("invalid credentials")]
    InvalidCredentials,

    #[error("session not found or expired")]
    SessionExpired,

    #[error("not signed in")]
    Unauthenticated,

    /// Brute-force protection tripped; `Retry-After` carries `retry_after_secs`.
    #[error("too many failed attempts; retry in {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },

    /// Aggregated business-rule violations, rendered as `422` via the shared
    /// multi-error envelope so each failed rule carries its own `source.pointer`.
    #[error(transparent)]
    Validation(#[from] validation::ValidationErrors),

    #[error("password hashing failed")]
    Password,

    #[error("database error: {0}")]
    Database(#[from] db::Error),
}

impl crate::telemetry::HandlerErrorCode for AuthError {
    /// Kept arm-for-arm with [`AuthError::into_jsonapi_error`] so the
    /// `charter.error.code` span tag matches the code the client received.
    /// `Password`/`Database` collapse to `internal_error`; the specific
    /// cause stays in the log line, not the dashboard.
    fn error_code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "BAD_REQUEST",
            Self::InvalidJson(_) => "INVALID_JSON",
            Self::Forbidden => "FORBIDDEN",
            Self::InvalidCredentials => "INVALID_CREDENTIALS",
            Self::SessionExpired => "SESSION_EXPIRED",
            Self::Unauthenticated => "UNAUTHENTICATED",
            Self::RateLimited { .. } => "RATE_LIMITED",
            Self::Validation(_) => "VALIDATION_ERROR",
            Self::Password | Self::Database(_) => "internal_error",
        }
    }
}

impl From<argon2::password_hash::Error> for AuthError {
    fn from(err: argon2::password_hash::Error) -> Self {
        tracing::error!(error = %err, "argon2 password hashing/verification failed");
        Self::Password
    }
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        if let Self::Validation(errors) = self {
            return errors.into_response();
        }

        // Capture before `self` is consumed by the match below.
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
            // Rendered directly in `into_response`; kept only for exhaustiveness.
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

/// A single 422 email error for the anti-enumeration contract: an
/// invalid-format address and an already-registered one are byte-identical,
/// so callers can't probe which accounts exist.
pub(crate) fn email_rejected() -> AuthError {
    AuthError::Validation(validation::ValidationErrors {
        errors: vec![validation::FieldError {
            field: "email".to_owned(),
            code: "invalid_email",
            message: "must be a valid email address".to_owned(),
        }],
    })
}
