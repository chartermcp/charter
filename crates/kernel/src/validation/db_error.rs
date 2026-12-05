//! One mapping from a database constraint failure to its JSON:API error, used
//! by every plane that writes rows.
//!
//! The planes each carry their own database error type, so they describe the
//! failure with [`DbFailure`] rather than handing one over. Nothing here ever
//! puts a column *value* in the response: Postgres names the conflicting values
//! in its `DETAIL` line, and a caller whose row filters hide the other row
//! could otherwise read them back out of the error.

use crate::validation::codes;
use crate::validation::error::{ErrorSource, JsonApiError, field_to_pointer};

/// A database constraint failure, described without reference to any driver or
/// repository error type.
#[derive(Debug, Clone, Copy)]
pub enum DbFailure<'a> {
    /// A unique index already holds the submitted value.
    Unique {
        constraint: Option<&'a str>,
        detail: Option<&'a str>,
    },
    /// A referenced row doesn't exist.
    ForeignKey {
        constraint: Option<&'a str>,
        detail: Option<&'a str>,
    },
    /// A `NOT NULL` column got no value.
    NotNull { column: Option<&'a str> },
    /// A `CHECK` constraint refused the value.
    Check { constraint: Option<&'a str> },
    /// DDL was asked for inside Charter's reserved `metadata_` namespace.
    ReservedName(&'a str),
    /// Anything with no structured classification. The cause belongs in the
    /// log, so callers log it themselves before mapping.
    Internal,
}

/// The owned twin of [`DbFailure`], for error types that outlive the driver
/// error they were built from.
#[derive(Debug, Clone)]
pub enum OwnedDbFailure {
    Unique {
        constraint: Option<String>,
        detail: Option<String>,
    },
    ForeignKey {
        constraint: Option<String>,
        detail: Option<String>,
    },
    NotNull {
        column: Option<String>,
    },
    Check {
        constraint: Option<String>,
    },
    ReservedName(String),
    Internal,
}

impl DbFailure<'_> {
    /// The JSON:API `code` [`map_db_failure`] renders for this failure. Split
    /// out so a span tag can be set without building the whole error object.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unique { .. } => codes::CONFLICT,
            Self::ForeignKey { .. } => codes::FOREIGN_KEY_VIOLATION,
            Self::NotNull { .. } => codes::MISSING_FIELD,
            Self::Check { .. } => codes::CHECK_VIOLATION,
            Self::ReservedName(_) => codes::RESERVED_PREFIX,
            Self::Internal => codes::INTERNAL_ERROR,
        }
    }

    /// Copy the borrowed strings so the failure can outlive its source error.
    #[must_use]
    pub fn into_owned(self) -> OwnedDbFailure {
        match self {
            Self::Unique { constraint, detail } => OwnedDbFailure::Unique {
                constraint: constraint.map(str::to_owned),
                detail: detail.map(str::to_owned),
            },
            Self::ForeignKey { constraint, detail } => OwnedDbFailure::ForeignKey {
                constraint: constraint.map(str::to_owned),
                detail: detail.map(str::to_owned),
            },
            Self::NotNull { column } => OwnedDbFailure::NotNull {
                column: column.map(str::to_owned),
            },
            Self::Check { constraint } => OwnedDbFailure::Check {
                constraint: constraint.map(str::to_owned),
            },
            Self::ReservedName(name) => OwnedDbFailure::ReservedName(name.to_owned()),
            Self::Internal => OwnedDbFailure::Internal,
        }
    }
}

impl OwnedDbFailure {
    /// Borrow as a [`DbFailure`] so both forms share one mapping.
    #[must_use]
    pub fn as_borrowed(&self) -> DbFailure<'_> {
        match self {
            Self::Unique { constraint, detail } => DbFailure::Unique {
                constraint: constraint.as_deref(),
                detail: detail.as_deref(),
            },
            Self::ForeignKey { constraint, detail } => DbFailure::ForeignKey {
                constraint: constraint.as_deref(),
                detail: detail.as_deref(),
            },
            Self::NotNull { column } => DbFailure::NotNull {
                column: column.as_deref(),
            },
            Self::Check { constraint } => DbFailure::Check {
                constraint: constraint.as_deref(),
            },
            Self::ReservedName(name) => DbFailure::ReservedName(name),
            Self::Internal => DbFailure::Internal,
        }
    }

    /// The JSON:API `code` this failure renders as.
    #[must_use]
    pub fn code(&self) -> &'static str {
        self.as_borrowed().code()
    }
}

/// The status and error object for `failure`.
///
/// Unique violations are `409`; every other constraint is `422`, since the
/// caller can fix the body and retry. [`DbFailure::Internal`] is the only `500`,
/// and its detail says nothing about the cause.
#[must_use]
pub fn map_db_failure(failure: &DbFailure<'_>) -> (u16, JsonApiError) {
    let code = failure.code();
    let (status, title, detail, pointer) = match *failure {
        DbFailure::Unique { constraint, detail } => (
            409_u16,
            "Conflict",
            unique_detail(constraint, detail),
            single_column(detail),
        ),
        DbFailure::ForeignKey { constraint, detail } => (
            422_u16,
            "Validation Error",
            foreign_key_detail(constraint, detail),
            single_column(detail),
        ),
        DbFailure::NotNull { column } => (
            422_u16,
            "Validation Error",
            column.map_or_else(
                || "a required value is missing".to_owned(),
                |c| format!("`{c}` is required"),
            ),
            column.map(str::to_owned),
        ),
        DbFailure::Check { constraint } => (
            422_u16,
            "Validation Error",
            constraint.map_or_else(
                || "a value violates a check constraint".to_owned(),
                |c| format!("a value violates check constraint `{c}`"),
            ),
            None,
        ),
        DbFailure::ReservedName(name) => (
            422_u16,
            "Validation Error",
            format!("`{name}` is reserved for Charter's own tables"),
            None,
        ),
        DbFailure::Internal => (
            500_u16,
            "Internal Server Error",
            "an internal error occurred".to_owned(),
            None,
        ),
    };

    (
        status,
        JsonApiError {
            status: status.to_string(),
            code,
            title,
            detail,
            source: pointer.map(|column| ErrorSource {
                pointer: Some(field_to_pointer(&column)),
                parameter: None,
            }),
        },
    )
}

/// The column names a Postgres `DETAIL: Key (...)=(...)` line lists.
///
/// `Key (resource_id, name)=(8c3e..., title) already exists.` yields
/// `["resource_id", "name"]`, and a line of another shape yields `None`. Only
/// names are returned; the values are deliberately left behind.
///
/// An index over a jsonb key reports its whole expression as the column, so
/// `((data ->> 'email'::text))` reduces to `email` — the name the caller sent.
#[must_use]
pub fn parse_key_columns(detail: &str) -> Option<Vec<String>> {
    let after_key = detail.trim_start().strip_prefix("Key (")?;
    let (columns, _values) = after_key.split_once(")=(")?;
    let columns: Vec<String> = columns.split(',').map(jsonb_key_or_column).collect();
    if columns.iter().any(String::is_empty) {
        return None;
    }
    Some(columns)
}

/// The key an expression index extracts, or the column text as written.
fn jsonb_key_or_column(column: &str) -> String {
    let after_arrow = column.split("->>").nth(1).unwrap_or(column).trim();
    let Some(quoted) = after_arrow.strip_prefix('\'') else {
        return column.trim().to_owned();
    };
    quoted
        .split_once('\'')
        .map_or_else(|| column.trim().to_owned(), |(key, _)| key.to_owned())
}

/// The one column a `DETAIL` line names, or `None` when it names several (or
/// none) — the pointer and the singular message only make sense for one.
fn single_column(detail: Option<&str>) -> Option<String> {
    let mut columns = detail.and_then(parse_key_columns)?;
    (columns.len() == 1).then(|| columns.remove(0))
}

fn unique_detail(constraint: Option<&str>, detail: Option<&str>) -> String {
    match detail.and_then(parse_key_columns) {
        Some(columns) if columns.len() == 1 => {
            format!("the value for `{}` is already in use", columns[0])
        }
        Some(columns) => format!("a record with the same {} already exists", columns.join(", ")),
        None => constraint.map_or_else(
            || "a record with the same unique value already exists".to_owned(),
            |c| format!("a record already exists with this value for `{c}`"),
        ),
    }
}

fn foreign_key_detail(constraint: Option<&str>, detail: Option<&str>) -> String {
    match detail.and_then(parse_key_columns) {
        Some(columns) if columns.len() == 1 => {
            format!("the referenced record for `{}` does not exist", columns[0])
        }
        Some(_) => "a referenced record does not exist".to_owned(),
        None => constraint.map_or_else(
            || "a referenced record does not exist".to_owned(),
            |c| format!("a referenced record required by `{c}` does not exist"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{DbFailure, map_db_failure, parse_key_columns};
    use crate::testing::TestResponse;
    use crate::validation::codes;
    const UNIQUE_DETAIL: &str = "Key (email)=(victim@example.com) already exists.";
    const FK_DETAIL: &str =
        r#"Key (resource_id)=(8c3e2f1a-0000-0000-0000-000000000000) is not present in table "resources"."#;

    #[test]
    fn parse_key_columns_reads_a_single_column() {
        assert_eq!(
            parse_key_columns("Key (name)=(posts) already exists."),
            Some(vec!["name".to_owned()])
        );
    }

    #[test]
    fn parse_key_columns_reads_a_compound_key() {
        assert_eq!(
            parse_key_columns("Key (resource_id, name)=(abc-123, title) already exists."),
            Some(vec!["resource_id".to_owned(), "name".to_owned()])
        );
    }

    #[test]
    fn parse_key_columns_reads_a_foreign_key_line() {
        assert_eq!(parse_key_columns(FK_DETAIL), Some(vec!["resource_id".to_owned()]));
    }

    #[test]
    fn parse_key_columns_reduces_a_jsonb_expression_index_to_its_key() {
        assert_eq!(
            parse_key_columns("Key ((data ->> 'email'::text))=(victim@example.com) already exists."),
            Some(vec!["email".to_owned()])
        );
    }

    #[test]
    fn parse_key_columns_rejects_an_unrelated_line() {
        assert!(parse_key_columns("something unrelated").is_none());
    }

    #[test]
    fn parse_key_columns_rejects_an_empty_column_list() {
        assert!(parse_key_columns("Key ()=() already exists.").is_none());
    }

    #[test]
    fn a_unique_violation_names_the_column_but_never_the_value() {
        let (status, error) = map_db_failure(&DbFailure::Unique {
            constraint: Some("users_email_key"),
            detail: Some(UNIQUE_DETAIL),
        });
        TestResponse::from_error(status, &error)
            .assert_conflict()
            .assert_error_code(codes::CONFLICT)
            .assert_json_path("errors.0.detail", "the value for `email` is already in use")
            .assert_json_path("errors.0.source.pointer", "/data/attributes/email")
            .assert_json_path_where("errors.0.detail", |detail: String| {
                !detail.contains("victim@example.com")
            });
    }

    #[test]
    fn a_compound_unique_violation_lists_the_columns_and_carries_no_pointer() {
        let (_, error) = map_db_failure(&DbFailure::Unique {
            constraint: None,
            detail: Some("Key (resource_id, name)=(abc, title) already exists."),
        });
        assert_eq!(error.detail, "a record with the same resource_id, name already exists");
        assert!(error.source.is_none());
    }

    #[test]
    fn a_unique_violation_with_no_detail_stays_generic() {
        let (_, error) = map_db_failure(&DbFailure::Unique {
            constraint: None,
            detail: None,
        });
        assert_eq!(error.detail, "a record with the same unique value already exists");
    }

    #[test]
    fn a_foreign_key_violation_is_unprocessable_and_omits_the_value() {
        let (status, error) = map_db_failure(&DbFailure::ForeignKey {
            constraint: Some("fk_resource"),
            detail: Some(FK_DETAIL),
        });
        TestResponse::from_error(status, &error)
            .assert_unprocessable()
            .assert_error_code(codes::FOREIGN_KEY_VIOLATION)
            .assert_json_path(
                "errors.0.detail",
                "the referenced record for `resource_id` does not exist",
            )
            .assert_json_path_where("errors.0.detail", |detail: String| !detail.contains("8c3e2f1a"));
    }

    #[test]
    fn a_not_null_violation_is_a_missing_field_pointing_at_the_column() {
        let (status, error) = map_db_failure(&DbFailure::NotNull { column: Some("title") });
        TestResponse::from_error(status, &error)
            .assert_unprocessable()
            .assert_invalid(&["title"])
            .assert_error_code(codes::MISSING_FIELD)
            .assert_json_path("errors.0.detail", "`title` is required")
            .assert_json_path("errors.0.source.pointer", "/data/attributes/title");
    }

    #[test]
    fn a_check_violation_names_the_constraint() {
        let (status, error) = map_db_failure(&DbFailure::Check {
            constraint: Some("positive_amount"),
        });
        TestResponse::from_error(status, &error)
            .assert_unprocessable()
            .assert_error_code(codes::CHECK_VIOLATION)
            .assert_json_path_where("errors.0.detail", |detail: String| detail.contains("positive_amount"));
    }

    #[test]
    fn a_reserved_name_is_unprocessable() {
        let (status, error) = map_db_failure(&DbFailure::ReservedName("metadata_users"));
        TestResponse::from_error(status, &error)
            .assert_unprocessable()
            .assert_error_code(codes::RESERVED_PREFIX)
            .assert_json_path_where("errors.0.detail", |detail: String| detail.contains("metadata_users"));
    }

    #[test]
    fn an_internal_failure_says_nothing_about_the_cause() {
        let (status, error) = map_db_failure(&DbFailure::Internal);
        TestResponse::from_error(status, &error)
            .assert_internal_server_error()
            .assert_server_error()
            .assert_error_code(codes::INTERNAL_ERROR)
            .assert_json_path("errors.0.detail", "an internal error occurred");
    }

    #[test]
    fn the_owned_form_maps_identically() {
        let borrowed = DbFailure::Unique {
            constraint: Some("users_email_key"),
            detail: Some(UNIQUE_DETAIL),
        };
        let owned = borrowed.into_owned();
        assert_eq!(owned.code(), borrowed.code());
        assert_eq!(
            map_db_failure(&owned.as_borrowed()).1.detail,
            map_db_failure(&borrowed).1.detail
        );
    }

    #[test]
    fn every_status_and_code_pair_is_stable() {
        let cases = [
            (
                DbFailure::Unique {
                    constraint: None,
                    detail: None,
                },
                409_u16,
                codes::CONFLICT,
            ),
            (
                DbFailure::ForeignKey {
                    constraint: None,
                    detail: None,
                },
                422_u16,
                codes::FOREIGN_KEY_VIOLATION,
            ),
            (DbFailure::NotNull { column: None }, 422_u16, codes::MISSING_FIELD),
            (DbFailure::Check { constraint: None }, 422_u16, codes::CHECK_VIOLATION),
            (DbFailure::ReservedName("metadata_x"), 422_u16, codes::RESERVED_PREFIX),
            (DbFailure::Internal, 500_u16, codes::INTERNAL_ERROR),
        ];
        for (failure, expected_status, expected_code) in cases {
            let (status, error) = map_db_failure(&failure);
            assert_eq!(status, expected_status);
            assert_eq!(error.code, expected_code);
            assert_eq!(error.status, expected_status.to_string());
            assert_eq!(
                error.code,
                failure.code(),
                "`code()` must match what the mapper renders"
            );
        }
    }
}
