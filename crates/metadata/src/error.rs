use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sqlx::error::ErrorKind;
use sqlx::postgres::PgDatabaseError;
use validation::{ErrorDocument, ErrorSource, JsonApiError};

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

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error) = self.into_jsonapi_error();
        ErrorDocument { errors: vec![error] }.into_response_with(status)
    }
}

impl ApiError {
    fn into_jsonapi_error(self) -> (StatusCode, JsonApiError) {
        match self {
            ApiError::NotFound => simple(StatusCode::NOT_FOUND, "not_found", "Not Found", self.to_string()),
            ApiError::Conflict(msg) => simple(StatusCode::CONFLICT, "conflict", "Conflict", msg),
            ApiError::BadRequest(msg) => simple(StatusCode::BAD_REQUEST, "bad_request", "Bad Request", msg),
            ApiError::Database(err) => map_database_error(err),
            ApiError::Json(err) => {
                tracing::error!(error = %err, "json serialization error");
                simple(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "Internal Server Error",
                    "an internal error occurred".to_string(),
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

fn map_database_error(err: sqlx::Error) -> (StatusCode, JsonApiError) {
    let Some(db_err) = err.as_database_error() else {
        tracing::error!(error = %err, "non-database sqlx error");
        return simple(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Internal Server Error",
            "an internal error occurred".to_string(),
        );
    };

    let pg = db_err.try_downcast_ref::<PgDatabaseError>();
    let detail_line = pg.and_then(|p| p.detail());

    match db_err.kind() {
        ErrorKind::UniqueViolation => {
            let status = StatusCode::CONFLICT;
            let (detail, source) = match detail_line.and_then(parse_key_detail) {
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
                    "a record with the same unique value already exists".to_string(),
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
        ErrorKind::ForeignKeyViolation => {
            let status = StatusCode::BAD_REQUEST;
            let (detail, source) = match detail_line.and_then(parse_key_detail) {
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
                _ => (
                    "a referenced record does not exist".to_string(),
                    None,
                ),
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
        ErrorKind::NotNullViolation => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            let column = pg.and_then(|p| p.column()).unwrap_or("(unknown)");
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
        ErrorKind::CheckViolation => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            let constraint = pg.and_then(|p| p.constraint()).unwrap_or("(unknown)");
            simple(
                status,
                "check_violation",
                "Validation Error",
                format!("value violates check constraint `{constraint}`"),
            )
        }
        _ => {
            tracing::error!(error = %err, "unhandled database error");
            simple(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Internal Server Error",
                "an internal error occurred".to_string(),
            )
        }
    }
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
///   `Key (resource_id)=(8c3e...) is not present in table "sn_resources".`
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
    let vals = &rest[..end];
    let columns = cols.split(", ").map(|s| s.trim().to_string()).collect();
    let values = vals.split(", ").map(|s| s.trim().to_string()).collect();
    Some(KeyDetail { columns, values })
}

#[cfg(test)]
mod tests {
    use super::parse_key_detail;

    #[test]
    fn single_column_unique() {
        let kd =
            parse_key_detail("Key (name)=(posts) already exists.").expect("parse");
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
            r#"Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table "sn_resources"."#,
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
