//! JSON:API error type for the `/registry` registry handlers.
//!
//! Distinct from the records plane's `ServiceError`
//! (`crate::services::resource`), which `handlers::records` maps separately.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use validation::{ErrorDocument, ErrorSource, JsonApiError};

#[derive(Debug, thiserror::Error)]
pub(crate) enum MetadataError {
    #[error("resource not found")]
    NotFound,

    /// A field definition still has resource bindings — refuse the mutation
    /// (a type change) or the delete until the caller detaches them.
    #[error("field is bound to {count} resource(s); detach it first")]
    Bound { count: u64 },

    #[error("database error: {0}")]
    Database(#[from] db::Error),

    /// jsonb translation failure building a repository input. Logged, not returned.
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    /// Rendered as a `422` multi-error envelope, one `source.pointer` per rule.
    #[error(transparent)]
    Validation(#[from] validation::ValidationErrors),
}

/// Lossless mapping from `registry::RegistryError`, which is shaped 1:1 with
/// this type so JSON:API rendering stays identical either way.
impl From<registry::RegistryError> for MetadataError {
    fn from(err: registry::RegistryError) -> Self {
        match err {
            registry::RegistryError::NotFound => Self::NotFound,
            registry::RegistryError::Bound { count } => Self::Bound { count },
            registry::RegistryError::Validation(errors) => Self::Validation(errors),
            registry::RegistryError::Database(err) => Self::Database(err),
            registry::RegistryError::Json(err) => Self::Json(err),
        }
    }
}

impl IntoResponse for MetadataError {
    fn into_response(self) -> Response {
        if let Self::Validation(errors) = self {
            return errors.into_response();
        }

        let (status, error) = self.into_jsonapi_error();
        ErrorDocument {
            errors: vec![error],
        }
        .into_response_with(status)
    }
}

impl MetadataError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            Self::NotFound => simple(
                StatusCode::NOT_FOUND,
                "not_found",
                "Not Found",
                self.to_string(),
            ),
            Self::Bound { .. } => {
                simple(StatusCode::CONFLICT, "bound", "Conflict", self.to_string())
            }
            Self::Database(err) => map_database_error(err),
            Self::Json(ref err) => {
                tracing::error!(error = %err, "json serialization error");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_owned(),
                )
            }
            // Handled above by the multi-error envelope; unreachable in practice.
            Self::Validation(errors) => simple(
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation_error",
                "Validation Error",
                errors.to_string(),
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

/// Classifies a [`db::Error`] so [`map_database_error`] and
/// `HandlerErrorCode::error_code` can never disagree on the code.
const fn database_error_code(err: &db::Error) -> &'static str {
    match err {
        db::Error::UniqueViolation { .. } => "conflict",
        db::Error::ForeignKeyViolation { .. } => "foreign_key_violation",
        db::Error::NotNullViolation { .. } => "missing_field",
        db::Error::CheckViolation { .. } => "check_violation",
        db::Error::ReservedTableName(_) => "reserved_prefix",
        db::Error::InvalidJsonKey(_) | db::Error::Sqlx(_) | db::Error::Internal(_) => {
            "internal_error"
        }
    }
}

impl crate::telemetry::HandlerErrorCode for MetadataError {
    fn error_code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Bound { .. } => "bound",
            Self::Database(err) => database_error_code(err),
            Self::Json(_) => "internal_error",
            Self::Validation(_) => "validation_error",
        }
    }
}

fn map_database_error(err: db::Error) -> (StatusCode, JsonApiError) {
    let code = database_error_code(&err);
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
                    code,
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
                    code,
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
                    code,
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
                code,
                "Validation Error",
                format!("value violates check constraint `{constraint}`"),
            )
        }
        db::Error::ReservedTableName(name) => simple(
            StatusCode::UNPROCESSABLE_ENTITY,
            code,
            "Validation Error",
            format!("`{name}` is reserved for Charter's own tables"),
        ),
        other @ (db::Error::InvalidJsonKey(_) | db::Error::Sqlx(_) | db::Error::Internal(_)) => {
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
                code,
                "Internal Server Error",
                "an internal error occurred".to_owned(),
            )
        }
    }
}

/// True iff `err` wraps a Postgres `42P01 undefined_table` error — the raw
/// SQLSTATE code, since `db`'s classifier doesn't lift this into a variant.
fn undefined_table_code(err: &db::Error) -> bool {
    let db::Error::Sqlx(sqlx_err) = err else {
        return false;
    };
    sqlx_err
        .as_database_error()
        .is_some_and(|e| e.code().as_deref() == Some("42P01"))
}

struct KeyDetail {
    columns: Vec<String>,
    values: Vec<String>,
}

/// Parses a Postgres `DETAIL: Key (col1, col2)=(v1, v2) ...` line, e.g.
/// `Key (resource_id, name)=(8c3e..., title) already exists.`. Returns `None`
/// if the line doesn't match; callers fall back to a generic message.
fn parse_key_detail(detail: &str) -> Option<KeyDetail> {
    let after_key = detail.trim_start().strip_prefix("Key (")?;
    let (cols, rest) = after_key.split_once(")=(")?;
    // `) ` is the actual postgres terminator; a naive `rfind(')')` would
    // over-eat if a value itself contains `)`.
    let end = rest.find(") ")?;
    #[expect(clippy::string_slice)] // invariant: `end` is a byte offset returned by str::find
    let vals = &rest[..end];
    let columns = cols.split(", ").map(|s| s.trim().to_owned()).collect();
    let values = vals.split(", ").map(|s| s.trim().to_owned()).collect();
    Some(KeyDetail { columns, values })
}

#[cfg(test)]
mod tests {
    use super::parse_key_detail;

    #[test]
    fn parse_key_detail_extracts_a_single_column_key() {
        let kd = parse_key_detail("Key (name)=(posts) already exists.").expect("parse");
        assert_eq!(kd.columns, vec!["name"]);
        assert_eq!(kd.values, vec!["posts"]);
    }

    #[test]
    fn parse_key_detail_extracts_a_compound_column_key() {
        let kd = parse_key_detail("Key (resource_id, name)=(abc-123, title) already exists.")
            .expect("parse");
        assert_eq!(kd.columns, vec!["resource_id", "name"]);
        assert_eq!(kd.values, vec!["abc-123", "title"]);
    }

    #[test]
    fn parse_key_detail_extracts_the_column_from_a_foreign_key_violation_message() {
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
