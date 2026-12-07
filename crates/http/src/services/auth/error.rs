//! JSON:API error type for the `/api/auth/*` handlers. Codes come from
//! [`kernel::validation::codes`], the vocabulary every plane shares.

use crate::http::{JsonApiRespond, auth_validation_errors_response};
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
    Database(#[from] database::db::Error),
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
            // Auth bodies are flat JSON (`email`, `password`, …), so pointers
            // stay `/email` rather than `/data/attributes/email`.
            return auth_validation_errors_response(errors);
        }

        // Capture before `self` is consumed by the match below.
        let retry_after = if let Self::RateLimited { retry_after_secs } = &self {
            Some(*retry_after_secs)
        } else {
            None
        };

        let (status, error) = self.into_jsonapi_error();
        let mut response = ErrorDocument { errors: vec![error] }.into_response_with(status);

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
            Self::BadRequest(msg) => simple(StatusCode::BAD_REQUEST, codes::BAD_REQUEST, "Bad Request", msg),
            Self::InvalidJson(msg) => simple(StatusCode::BAD_REQUEST, codes::INVALID_JSON, "Invalid JSON", msg),
            Self::Forbidden => simple(StatusCode::FORBIDDEN, codes::FORBIDDEN, "Forbidden", self.to_string()),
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

/// Machine code for a sign-up that could not complete without revealing
/// whether the address is already registered. Distinct from format failures
/// (`invalid_email`) so clients never treat a taken address as malformed.
pub(crate) const SIGNUP_FAILED_CODE: &str = "signup_failed";

/// Neutral detail: does not claim a bad format and does not claim the account
/// exists. Points callers at sign-in or another address without an existence
/// oracle.
pub(crate) const SIGNUP_FAILED_DETAIL: &str =
    "Unable to complete sign-up with this email. Try signing in or use a different email.";

/// 422 used when sign-up cannot proceed for a well-formed email without
/// disclosing whether that address already has an account (pre-check hit or
/// unique-index race). Malformed addresses stay `invalid_email` via request
/// validation instead.
pub(crate) fn signup_failed() -> AuthError {
    AuthError::Validation(kernel::validation::ValidationErrors {
        errors: vec![kernel::validation::FieldError {
            field: "email".to_owned(),
            code: SIGNUP_FAILED_CODE,
            message: SIGNUP_FAILED_DETAIL.to_owned(),
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::AuthError;
    use crate::telemetry::HandlerErrorCode;
    use kernel::testing::TestResponse;
    use kernel::validation::codes;

    fn one_of_each_variant() -> Vec<AuthError> {
        vec![
            AuthError::BadRequest("bad".to_owned()),
            AuthError::InvalidJson("bad json".to_owned()),
            AuthError::Forbidden,
            AuthError::InvalidCredentials,
            AuthError::SessionExpired,
            AuthError::Unauthenticated,
            AuthError::RateLimited { retry_after_secs: 30 },
            AuthError::Password,
            AuthError::Database(database::db::Error::Internal("boom".to_owned())),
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
        let err = AuthError::Database(database::db::Error::Internal("users table is gone".to_owned()));
        let (status, error) = err.into_jsonapi_error();
        TestResponse::from_error(status.as_u16(), &error)
            .assert_internal_server_error()
            .assert_error_code(codes::INTERNAL_ERROR)
            .assert_json_path("errors.0.detail", "an internal error occurred")
            .assert_json_missing_path("errors.0.source");
    }

    #[tokio::test]
    async fn validation_pointers_match_the_flat_auth_body() {
        use axum::response::IntoResponse;
        use kernel::validation::{FieldError, ValidationErrors};

        let err = AuthError::Validation(ValidationErrors {
            errors: vec![
                FieldError {
                    field: "email".to_owned(),
                    code: "invalid_email",
                    message: "must be a valid email address".to_owned(),
                },
                FieldError {
                    field: "password".to_owned(),
                    code: "min_length",
                    message: "must be at least 12 characters".to_owned(),
                },
                FieldError {
                    field: "name".to_owned(),
                    code: "required",
                    message: "must not be blank".to_owned(),
                },
            ],
        });

        let response = err.into_response();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");

        TestResponse::new(status.as_u16(), body)
            .assert_unprocessable()
            .assert_json_path("errors.0.source.pointer", "/email")
            .assert_json_path("errors.1.source.pointer", "/password")
            .assert_json_path("errors.2.source.pointer", "/name");
    }

    #[tokio::test]
    async fn signup_failed_is_opaque_and_points_at_email() {
        use super::{SIGNUP_FAILED_CODE, SIGNUP_FAILED_DETAIL, signup_failed};
        use axum::response::IntoResponse;

        let response = signup_failed().into_response();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");

        TestResponse::new(status.as_u16(), body)
            .assert_unprocessable()
            .assert_error_code(SIGNUP_FAILED_CODE)
            .assert_json_path("errors.0.detail", SIGNUP_FAILED_DETAIL)
            .assert_json_path("errors.0.source.pointer", "/email");
    }
}
