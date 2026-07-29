//! JSON:API error type shared by the registry (and install) handlers, ported
//! from the former `metadata` crate.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use validation::{ErrorDocument, ErrorSource, JsonApiError};

/// Errors surfaced by registry handlers. Every variant maps to a JSON:API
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

    /// 400 on the `/api/auth` plane (uppercase `BAD_REQUEST`). Distinct from
    /// [`Self::BadRequest`] (registry/install, lowercase `bad_request`) so each
    /// plane keeps its established wire contract.
    #[error("{0}")]
    AuthBadRequest(String),

    #[error("database error: {0}")]
    Database(#[from] db::Error),

    #[error("setup error: {0}")]
    Setup(#[from] sqlx::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("authentication required")]
    Unauthorized,

    #[error("admin role required")]
    Forbidden,

    /// 403 on the `/api/auth` plane. Distinct from [`Self::Forbidden`] (the
    /// registry-admin denial, lowercase `forbidden`) so each plane keeps its
    /// established wire contract — the auth surface uses uppercase codes.
    #[error("forbidden")]
    AuthForbidden,

    /// One or more business-rule violations (e.g. password policy) reported
    /// together. Rendered as a `422` via the shared multi-error JSON:API
    /// envelope (`ValidationErrors::into_response`).
    #[error(transparent)]
    Validation(#[from] validation::ValidationErrors),

    /// JSON deserialization or content-type rejection. Carries the rejection
    /// message verbatim so clients see exactly which field was missing or
    /// malformed. Rendered as `400 INVALID_JSON` with `source.pointer = /data`.
    #[error("{0}")]
    InvalidJson(String),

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

    /// Password hashing/verification failed unexpectedly. Logged; body is the
    /// generic 500.
    #[error("password hashing failed")]
    Password,

    /// Setup already completed — the install endpoint is permanently closed.
    #[error("the api has already been installed")]
    AlreadyInstalled,

    /// The console-issued install JWT was missing, malformed, or failed any of
    /// the signature/issuer/audience/subject/expiry checks. Deliberately
    /// undifferentiated so callers can't probe which check failed.
    #[error("invalid or missing install token")]
    InvalidInstallToken,

    /// No install mechanism is configured: neither the console flow
    /// (`CHARTER_CONSOLE_URL` / `CHARTER_API_ID`) nor a static `CHARTER_SETUP_TOKEN`
    /// is set, so install credentials can't be verified — the endpoint can't
    /// operate until the operator configures one.
    #[error("the install endpoint is not configured")]
    SetupNotConfigured,

    /// Unexpected failure (e.g. password hashing or lock acquisition) that
    /// isn't a client error. Details are logged, not returned.
    #[error("an internal error occurred")]
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        // Multi-error rule failures (e.g. password policy) are emitted by the
        // shared validation envelope so every failed rule is reported at once,
        // each with its own `source.pointer`.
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

impl ApiError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            Self::NotFound => simple(
                StatusCode::NOT_FOUND,
                "not_found",
                "Not Found",
                self.to_string(),
            ),
            Self::Conflict(msg) => simple(StatusCode::CONFLICT, "conflict", "Conflict", msg),
            Self::BadRequest(msg) => {
                simple(StatusCode::BAD_REQUEST, "bad_request", "Bad Request", msg)
            }
            Self::AuthBadRequest(msg) => {
                simple(StatusCode::BAD_REQUEST, "BAD_REQUEST", "Bad Request", msg)
            }
            Self::Database(err) => map_database_error(err),
            Self::Setup(err) => {
                tracing::error!(error = %err, "setup store error");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
            Self::Json(err) => {
                tracing::error!(error = %err, "json serialization error");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
            Self::Unauthorized => simple(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Unauthorized",
                self.to_string(),
            ),
            Self::Forbidden => simple(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Forbidden",
                self.to_string(),
            ),
            Self::AuthForbidden => simple(
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "Forbidden",
                self.to_string(),
            ),
            // Rendered directly via `ValidationErrors::into_response` in
            // `into_response` above; this arm only keeps the match exhaustive.
            Self::Validation(_) => simple(
                StatusCode::UNPROCESSABLE_ENTITY,
                "VALIDATION_ERROR",
                "Validation Error",
                self.to_string(),
            ),
            Self::InvalidJson(_) => invalid_json(self.to_string()),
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
            Self::Password => {
                tracing::error!(error = ?self, "auth handler error");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
            Self::AlreadyInstalled => simple(
                StatusCode::CONFLICT,
                "already_installed",
                "Conflict",
                self.to_string(),
            ),
            Self::InvalidInstallToken => simple(
                StatusCode::UNAUTHORIZED,
                "invalid_install_token",
                "Unauthorized",
                self.to_string(),
            ),
            Self::SetupNotConfigured => simple(
                StatusCode::SERVICE_UNAVAILABLE,
                "setup_not_configured",
                "Service Unavailable",
                self.to_string(),
            ),
            Self::Internal => simple(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Internal Server Error",
                self.to_string(),
            ),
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

/// `400 INVALID_JSON` with a `source.pointer` of `/data`, mirroring the former
/// `auth` crate's malformed-body response.
fn invalid_json(detail: String) -> (StatusCode, JsonApiError) {
    let status = StatusCode::BAD_REQUEST;
    (
        status,
        JsonApiError {
            status: status.as_u16().to_string(),
            code: "INVALID_JSON",
            title: "Invalid JSON Body",
            detail,
            source: Some(ErrorSource {
                pointer: Some("/data".to_owned()),
                parameter: None,
            }),
        },
    )
}

fn map_database_error(err: db::Error) -> (StatusCode, JsonApiError) {
    match err {
        db::Error::UniqueViolation { detail, .. } => {
            let status = StatusCode::CONFLICT;
            let (detail, source) = match detail.as_deref().and_then(parse_key_detail) {
                Some(KeyDetail { columns, values }) if columns.len() == 1 => (
                    format!(
                        "the value `{}` for `{}` is already in use",
                        values[0], columns[0]
                    ),
                    Some(ErrorSource {
                        pointer: Some(format!("/data/attributes/{}", columns[0])),
                        parameter: None,
                    }),
                ),
                Some(KeyDetail { columns, values }) => (
                    format!(
                        "a record with the same {} already exists (values: {})",
                        columns.join(", "),
                        values.join(", ")
                    ),
                    None,
                ),
                None => (
                    "a record with the same unique value already exists".to_owned(),
                    None,
                ),
            };
            (
                status,
                JsonApiError {
                    status: status.as_u16().to_string(),
                    code: "conflict",
                    title: "Conflict",
                    detail,
                    source,
                },
            )
        }
        db::Error::ForeignKeyViolation { detail, .. } => {
            let status = StatusCode::BAD_REQUEST;
            let (detail, source) = match detail.as_deref().and_then(parse_key_detail) {
                Some(KeyDetail { columns, values }) if columns.len() == 1 => (
                    format!(
                        "referenced record for `{}`=`{}` does not exist",
                        columns[0], values[0]
                    ),
                    Some(ErrorSource {
                        pointer: Some(format!("/data/attributes/{}", columns[0])),
                        parameter: None,
                    }),
                ),
                _ => ("a referenced record does not exist".to_owned(), None),
            };
            (
                status,
                JsonApiError {
                    status: status.as_u16().to_string(),
                    code: "foreign_key_violation",
                    title: "Bad Request",
                    detail,
                    source,
                },
            )
        }
        db::Error::NotNullViolation { column } => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            let column = column.as_deref().unwrap_or("(unknown)");
            (
                status,
                JsonApiError {
                    status: status.as_u16().to_string(),
                    code: "missing_field",
                    title: "Validation Error",
                    detail: format!("`{column}` is required"),
                    source: Some(ErrorSource {
                        pointer: Some(format!("/data/attributes/{column}")),
                        parameter: None,
                    }),
                },
            )
        }
        db::Error::CheckViolation { constraint } => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            let constraint = constraint.as_deref().unwrap_or("(unknown)");
            simple(
                status,
                "check_violation",
                "Validation Error",
                format!("value violates check constraint `{constraint}`"),
            )
        }
        other @ (db::Error::InvalidJsonKey(_) | db::Error::Sqlx(_)) => {
            if undefined_table_code(&other) {
                tracing::error!(
                    error = %other,
                    "undefined_table; schema may have been dropped — restart `charter serve` (without --no-schema-init) to re-run ensure_schema"
                );
            } else {
                tracing::error!(error = %other, "unhandled database error");
            }
            simple(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Internal Server Error",
                "an internal error occurred".to_owned(),
            )
        }
    }
}

/// True iff `err` wraps a Postgres `42P01 undefined_table` error. The
/// classifier in `db` doesn't lift this into a structured variant, so the
/// only signal we have is the raw SQLSTATE code on the underlying sqlx error.
fn undefined_table_code(err: &db::Error) -> bool {
    let db::Error::Sqlx(sqlx_err) = err else {
        return false;
    };
    sqlx_err
        .as_database_error()
        .is_some_and(|e| e.code().as_deref() == Some("42P01"))
}

/// Parsed shape of a Postgres `DETAIL: Key (col1, col2)=(v1, v2) ...` line.
struct KeyDetail {
    columns: Vec<String>,
    values: Vec<String>,
}

/// Parse the structured `DETAIL` line that Postgres attaches to unique- and
/// foreign-key-violation errors:
///
///   `Key (name)=(posts) already exists.`
///   `Key (resource_id, name)=(8c3e..., title) already exists.`
///   `Key (resource_id)=(8c3e...) is not present in table "resources".`
///
/// Returns `None` if the line doesn't match — callers fall back to a generic
/// message.
fn parse_key_detail(detail: &str) -> Option<KeyDetail> {
    let after_key = detail.trim_start().strip_prefix("Key (")?;
    let (cols, rest) = after_key.split_once(")=(")?;
    // The values segment ends at `) ` followed by the rest of the message.
    // Naive `rfind(')')` would over-eat if values contain `)`; the `) ` pair
    // is the actual postgres terminator.
    let end = rest.find(") ")?;
    #[allow(clippy::string_slice)] // invariant: `end` is a byte offset returned by str::find
    let vals = &rest[..end];
    let columns = cols.split(", ").map(|s| s.trim().to_owned()).collect();
    let values = vals.split(", ").map(|s| s.trim().to_owned()).collect();
    Some(KeyDetail { columns, values })
}

#[cfg(test)]
mod tests {
    use super::parse_key_detail;

    #[test]
    fn single_column_unique() {
        let kd = parse_key_detail("Key (name)=(posts) already exists.").expect("parse");
        assert_eq!(kd.columns, vec!["name"]);
        assert_eq!(kd.values, vec!["posts"]);
    }

    #[test]
    fn compound_unique() {
        let kd = parse_key_detail("Key (resource_id, name)=(abc-123, title) already exists.")
            .expect("parse");
        assert_eq!(kd.columns, vec!["resource_id", "name"]);
        assert_eq!(kd.values, vec!["abc-123", "title"]);
    }

    #[test]
    fn fk_violation_shape() {
        let kd = parse_key_detail(
            r#"Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table "resources"."#,
        )
        .expect("parse");
        assert_eq!(kd.columns, vec!["resource_id"]);
        assert_eq!(kd.values, vec!["8c3e2f1a-0000-0000-0000-000000000000"]);
    }

    #[test]
    fn non_matching_returns_none() {
        assert!(parse_key_detail("something unrelated").is_none());
    }
}
