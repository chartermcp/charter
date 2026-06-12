//! JSON:API error type shared by the registry (and install) handlers, ported
//! from the former `metadata` crate.

use axum::http::StatusCode;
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

    #[error("database error: {0}")]
    Database(#[from] db::Error),

    #[error("setup error: {0}")]
    Setup(#[from] setup::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("authentication required")]
    Unauthorized,

    #[error("admin role required")]
    Forbidden,

    /// Setup already completed — the install endpoint is permanently closed.
    #[error("the api has already been installed")]
    AlreadyInstalled,

    /// The console-issued install JWT was missing, malformed, or failed any of
    /// the signature/issuer/audience/subject/expiry checks. Deliberately
    /// undifferentiated so callers can't probe which check failed.
    #[error("invalid or missing install token")]
    InvalidInstallToken,

    /// No install mechanism is configured: neither the console flow
    /// (`SNAAPI_CONSOLE_URL` / `SNAAPI_API_ID`) nor a static `SNAAPI_SETUP_TOKEN`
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
        let (status, error) = self.into_jsonapi_error();
        ErrorDocument {
            errors: vec![error],
        }
        .into_response_with(status)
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
        other @ (db::Error::EnvMissing(_) | db::Error::InvalidJsonKey(_) | db::Error::Sqlx(_)) => {
            if undefined_table_code(&other) {
                tracing::error!(
                    error = %other,
                    "undefined_table; schema may have been dropped — restart `snaapi serve` to re-run ensure_schema"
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
