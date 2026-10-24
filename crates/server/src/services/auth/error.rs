//! JSON:API error type for the `/api/auth/*` handlers. Codes come from
//! [`kernel::validation::codes`], the vocabulary every plane shares.

use crate::http::{JsonApiRespond, validation_errors_response};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use kernel::validation::{DbFailure, ErrorDocument, JsonApiError, codes, map_db_failure};

#[derive(Debug, thiserror::Error)]
pub(crate) enum AuthError {
    #[error("{0}")]
    BadRequest(String),

    /// Malformed JSON body, rendered as `400 invalid_json` with a structured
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
    Validation(#[from] kernel::validation::ValidationErrors),

    #[error("password hashing failed")]
    Password,

    #[error("database error: {0}")]
    Database(#[from] kernel::db::Error),
}

impl crate::telemetry::HandlerErrorCode for AuthError {
    /// Kept arm-for-arm with [`AuthError::into_jsonapi_error`] so the
    /// `charter.error.code` span tag matches the code the client received.
    /// `Password`/`Database` collapse to `internal_error`; the specific
    /// cause stays in the log line, not the dashboard.
    fn error_code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => codes::BAD_REQUEST,
            Self::InvalidJson(_) => codes::INVALID_JSON,
            Self::Forbidden => codes::FORBIDDEN,
            Self::InvalidCredentials => codes::INVALID_CREDENTIALS,
            Self::SessionExpired => codes::SESSION_EXPIRED,
            Self::Unauthenticated => codes::UNAUTHENTICATED,
            Self::RateLimited { .. } => codes::RATE_LIMITED,
            Self::Validation(_) => codes::VALIDATION_ERROR,
            Self::Password | Self::Database(_) => codes::INTERNAL_ERROR,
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
            return validation_errors_response(errors);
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
            Self::BadRequest(msg) => simple(
                StatusCode::BAD_REQUEST,
                codes::BAD_REQUEST,
                "Bad Request",
                msg,
            ),
            Self::InvalidJson(msg) => simple(
                StatusCode::BAD_REQUEST,
                codes::INVALID_JSON,
                "Invalid JSON",
                msg,
            ),
            Self::Forbidden => simple(
                StatusCode::FORBIDDEN,
                codes::FORBIDDEN,
                "Forbidden",
                self.to_string(),
            ),
            Self::InvalidCredentials => simple(
                StatusCode::UNAUTHORIZED,
                codes::INVALID_CREDENTIALS,
                "Invalid Credentials",
                self.to_string(),
            ),
            Self::SessionExpired => simple(
                StatusCode::UNAUTHORIZED,
                codes::SESSION_EXPIRED,
                "Session Expired",
                self.to_string(),
            ),
            Self::Unauthenticated => simple(
                StatusCode::UNAUTHORIZED,
                codes::UNAUTHENTICATED,
                "Unauthenticated",
                self.to_string(),
            ),
            Self::RateLimited { .. } => simple(
                StatusCode::TOO_MANY_REQUESTS,
                codes::RATE_LIMITED,
                "Too Many Requests",
                self.to_string(),
            ),
            // Rendered directly in `into_response`; kept only for exhaustiveness.
            Self::Validation(ref errors) => simple(
                StatusCode::UNPROCESSABLE_ENTITY,
                codes::VALIDATION_ERROR,
                "Validation Error",
                errors.to_string(),
            ),
            Self::Password => {
                tracing::error!("auth handler internal error (password hashing)");
                mapped_db(&DbFailure::Internal)
            }
            Self::Database(ref err) => {
                tracing::error!(error = %err, "auth handler database error");
                mapped_db(&DbFailure::Internal)
            }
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

/// A single 422 email error for the anti-enumeration contract: an
/// invalid-format address and an already-registered one are byte-identical,
/// so callers can't probe which accounts exist.
pub(crate) fn email_rejected() -> AuthError {
    AuthError::Validation(kernel::validation::ValidationErrors {
        errors: vec![kernel::validation::FieldError {
            field: "email".to_owned(),
            code: "invalid_email",
            message: "must be a valid email address".to_owned(),
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::AuthError;
    use crate::telemetry::HandlerErrorCode;
    use kernel::validation::codes;

    fn one_of_each_variant() -> Vec<AuthError> {
        vec![
            AuthError::BadRequest("bad".to_owned()),
            AuthError::InvalidJson("bad json".to_owned()),
            AuthError::Forbidden,
            AuthError::InvalidCredentials,
            AuthError::SessionExpired,
            AuthError::Unauthenticated,
            AuthError::RateLimited {
                retry_after_secs: 30,
            },
            AuthError::Password,
            AuthError::Database(kernel::db::Error::Internal("boom".to_owned())),
        ]
    }

    #[test]
    fn the_span_code_matches_the_rendered_code() {
        for case in one_of_each_variant() {
            let span_code = case.error_code();
            let (_, error) = case.into_jsonapi_error();
            assert_eq!(span_code, error.code);
        }
    }

    #[test]
    fn every_code_is_in_the_shared_vocabulary() {
        for case in one_of_each_variant() {
            let code = case.error_code();
            assert!(
                codes::ALL.contains(&code),
                "{code} is not in `kernel::validation::codes`"
            );
        }
    }

    #[test]
    fn an_internal_failure_reveals_nothing_about_the_cause() {
        let err = AuthError::Database(kernel::db::Error::Internal(
            "users table is gone".to_owned(),
        ));
        let (status, error) = err.into_jsonapi_error();
        assert_eq!(status, 500);
        assert_eq!(error.code, codes::INTERNAL_ERROR);
        assert_eq!(error.detail, "an internal error occurred");
    }
}
