//! Maps database and registry failures onto the [`ErrorData`] an MCP client sees.

use kernel::db::DatabaseError;
use kernel::registry::RegistryError;
use kernel::validation::{DbFailure, OwnedDbFailure, map_db_failure};
use rmcp::ErrorData;
use serde_json::{Value, json};

/// Map a port error onto the error an MCP client sees.
///
/// Constraint names are kept and Postgres `DETAIL` values are not. `42P01`
/// says `table` is missing; other driver and internal failures are generic and logged.
pub(crate) fn db_error(table: &str, err: &DatabaseError) -> ErrorData {
    match err {
        DatabaseError::InvalidJsonKey(key) => invalid_json_key(key),
        DatabaseError::ReservedTableName(name) => reserved_table_name(name),
        DatabaseError::UniqueViolation { constraint, detail } => {
            unique_violation(constraint.as_deref(), detail.as_deref())
        }
        DatabaseError::ForeignKeyViolation { constraint, detail } => {
            foreign_key_violation(constraint.as_deref(), detail.as_deref())
        }
        DatabaseError::NotNullViolation { column } => not_null_violation(column.as_deref()),
        DatabaseError::CheckViolation { constraint } => check_violation(constraint.as_deref()),
        DatabaseError::Backend(source) => map_driver_error(Some(table), source),
        DatabaseError::Internal(message) => map_internal(Some(table), message),
    }
}

/// Map a record-write constraint failure the same way REST does.
///
/// [`kernel::v1::ServiceError::Db`] already holds the classified failure.
/// Constraint cases are `invalid_params` and omit Postgres `DETAIL` values.
/// An unclassified failure stays a generic internal error.
pub(crate) fn record_db_error(failure: &OwnedDbFailure) -> ErrorData {
    let borrowed = failure.as_borrowed();
    if matches!(borrowed, DbFailure::Internal) {
        return query_failed();
    }
    let (_status, error) = map_db_failure(&borrowed);
    ErrorData::invalid_params(error.detail, None)
}

/// Map a [`kernel::db::Error`] the same way as [`db_error`].
///
/// Webhook, user, and resource lookups return this type rather than
/// [`DatabaseError`].
pub(crate) fn kernel_db_error(table: &str, err: &kernel::db::Error) -> ErrorData {
    map_kernel_error(Some(table), err)
}

/// Map a registry failure onto the error an MCP client sees.
///
/// Caller mistakes are `invalid_params`, with the failed checks or binding
/// count in `data` when present. Database driver text is logged, not returned.
pub(crate) fn registry_error(err: RegistryError) -> ErrorData {
    match err {
        RegistryError::Validation(errors) => {
            let message = errors.to_string();
            let details: Vec<Value> = errors
                .errors
                .into_iter()
                .map(|e| json!({ "field": e.field, "code": e.code, "message": e.message }))
                .collect();
            ErrorData::invalid_params(message, Some(json!({ "errors": details })))
        }
        RegistryError::Bound { count } => ErrorData::invalid_params(
            format!("field is bound to {count} resource(s); detach it first"),
            Some(json!({ "bound_count": count })),
        ),
        RegistryError::NotFound => ErrorData::invalid_params("resource not found", None),
        RegistryError::Database(err) => map_kernel_error(None, &err),
        RegistryError::Json(err) => ErrorData::internal_error(err.to_string(), None),
    }
}

fn map_kernel_error(table: Option<&str>, err: &kernel::db::Error) -> ErrorData {
    match err {
        kernel::db::Error::InvalidJsonKey(key) => invalid_json_key(key),
        kernel::db::Error::ReservedTableName(name) => reserved_table_name(name),
        kernel::db::Error::UniqueViolation { constraint, detail } => {
            unique_violation(constraint.as_deref(), detail.as_deref())
        }
        kernel::db::Error::ForeignKeyViolation { constraint, detail } => {
            foreign_key_violation(constraint.as_deref(), detail.as_deref())
        }
        kernel::db::Error::NotNullViolation { column } => not_null_violation(column.as_deref()),
        kernel::db::Error::CheckViolation { constraint } => check_violation(constraint.as_deref()),
        kernel::db::Error::Sqlx(source) => map_driver_error(table, source),
        kernel::db::Error::Internal(message) => map_internal(table, message),
        kernel::db::Error::UnsupportedScheme(_) => {
            tracing::error!(error = %err, table, "database query failed");
            query_failed()
        }
    }
}

fn invalid_json_key(key: &str) -> ErrorData {
    ErrorData::invalid_params(
        format!(
            "{key:?} is not a usable field name: use letters, digits, and underscores, \
             starting with a letter or underscore"
        ),
        None,
    )
}

fn reserved_table_name(name: &str) -> ErrorData {
    ErrorData::invalid_params(
        format!("{name:?} is reserved for Charter's own tables; pick another resource name"),
        None,
    )
}

fn unique_violation(constraint: Option<&str>, detail: Option<&str>) -> ErrorData {
    client_params(
        map_db_failure(&DbFailure::Unique { constraint, detail })
            .1
            .detail,
    )
}

fn foreign_key_violation(constraint: Option<&str>, detail: Option<&str>) -> ErrorData {
    client_params(
        map_db_failure(&DbFailure::ForeignKey { constraint, detail })
            .1
            .detail,
    )
}

fn not_null_violation(column: Option<&str>) -> ErrorData {
    client_params(map_db_failure(&DbFailure::NotNull { column }).1.detail)
}

fn check_violation(constraint: Option<&str>) -> ErrorData {
    client_params(map_db_failure(&DbFailure::Check { constraint }).1.detail)
}

fn client_params(message: String) -> ErrorData {
    ErrorData::invalid_params(message, None)
}

fn map_driver_error(table: Option<&str>, err: &sqlx::Error) -> ErrorData {
    if is_undefined_table(err) {
        tracing::warn!(error = %err, table, "database relation does not exist");
        return missing_table(table);
    }
    tracing::error!(error = %err, table, "database query failed");
    query_failed()
}

/// Postgres reports a missing relation as `42P01`. A typo'd resource name
/// reaches the driver: [`kernel::db::safe_table_name`] only checks spelling.
fn is_undefined_table(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(|db| db.code().as_deref() == Some("42P01"))
}

fn missing_table(table: Option<&str>) -> ErrorData {
    let message = table.map_or_else(
        || "the requested table does not exist".to_owned(),
        |table| format!("`{table}` does not exist"),
    );
    ErrorData::invalid_params(message, None)
}

fn map_internal(table: Option<&str>, message: &str) -> ErrorData {
    tracing::error!(error = %message, table, "database query failed");
    query_failed()
}

fn query_failed() -> ErrorData {
    ErrorData::internal_error("a database query failed", None)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::error::Error as StdError;
    use std::fmt;

    use kernel::db::{DatabaseError, Error as KernelError};
    use rmcp::ErrorData;
    use rmcp::model::ErrorCode;
    use serde_json::Value;
    use sqlx::error::{DatabaseError as SqlxDatabaseError, ErrorKind};

    use super::{RegistryError, db_error, kernel_db_error, record_db_error, registry_error};

    const DETAIL_VALUE: &str = "victim@example.com";
    const UNIQUE_DETAIL: &str = "Key (email)=(victim@example.com) already exists.";
    const FK_DETAIL: &str = "Key (owner_id)=(8c3e2f1a-1111-2222-3333-444455556666) \
        is not present in table \"secret_relation_zz\".";
    const LEAKED_RELATION: &str = "secret_relation_zz";
    const QUERY_FAILED: &str = "a database query failed";

    fn assert_hides(err: &ErrorData, leaked: &str) {
        assert!(
            !err.message.contains(leaked),
            "client message contained `{leaked}`: {}",
            err.message
        );
    }

    fn sqlx_database_error(code: &'static str, message: &'static str) -> sqlx::Error {
        sqlx::Error::from(FakeDbError { code, message })
    }

    #[derive(Debug)]
    struct FakeDbError {
        code: &'static str,
        message: &'static str,
    }

    impl fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.message)
        }
    }

    impl StdError for FakeDbError {}

    impl SqlxDatabaseError for FakeDbError {
        fn message(&self) -> &str {
            self.message
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.code))
        }

        fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            ErrorKind::Other
        }
    }

    #[test]
    fn a_record_write_unique_violation_is_invalid_params_without_the_value() {
        let err = record_db_error(&kernel::validation::OwnedDbFailure::Unique {
            constraint: Some("kilns_name_unique".to_owned()),
            detail: Some(UNIQUE_DETAIL.to_owned()),
        });
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message.as_ref(),
            "the value for `email` is already in use"
        );
        assert_hides(&err, DETAIL_VALUE);
        assert_hides(&err, "already exists.");
    }

    #[test]
    fn a_record_write_internal_failure_stays_internal() {
        let err = record_db_error(&kernel::validation::OwnedDbFailure::Internal);
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
    }

    #[test]
    fn unique_violation_is_invalid_params_without_the_detail_value() {
        let err = db_error(
            "orders",
            &DatabaseError::UniqueViolation {
                constraint: Some("users_email_key".to_owned()),
                detail: Some(UNIQUE_DETAIL.to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message.as_ref(),
            "the value for `email` is already in use"
        );
        assert_hides(&err, DETAIL_VALUE);
    }

    #[test]
    fn foreign_key_violation_is_invalid_params_without_the_detail_value() {
        let err = db_error(
            "orders",
            &DatabaseError::ForeignKeyViolation {
                constraint: Some("fk_owner".to_owned()),
                detail: Some(FK_DETAIL.to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message.as_ref(),
            "the referenced record for `owner_id` does not exist"
        );
        assert_hides(&err, "8c3e2f1a-1111-2222-3333-444455556666");
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn not_null_violation_is_invalid_params_without_a_detail_value() {
        let err = db_error(
            "orders",
            &DatabaseError::NotNullViolation {
                column: Some("title".to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(err.message.as_ref(), "`title` is required");
        assert_hides(&err, DETAIL_VALUE);
    }

    #[test]
    fn check_violation_is_invalid_params_without_a_detail_value() {
        let err = db_error(
            "orders",
            &DatabaseError::CheckViolation {
                constraint: Some("positive_amount".to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message.as_ref(),
            "a value violates check constraint `positive_amount`"
        );
        assert_hides(&err, DETAIL_VALUE);
    }

    #[test]
    fn invalid_json_key_stays_invalid_params() {
        let err = db_error(
            "orders",
            &DatabaseError::InvalidJsonKey("bad key".to_owned()),
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert!(err.message.contains("bad key"));
    }

    #[test]
    fn reserved_table_name_stays_invalid_params() {
        let err = db_error(
            "orders",
            &DatabaseError::ReservedTableName("metadata_users".to_owned()),
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert!(err.message.contains("metadata_users"));
    }

    #[test]
    fn backend_error_is_internal_and_hides_the_driver_text() {
        let err = db_error(
            "orders",
            &DatabaseError::Backend(sqlx_database_error(
                "XX000",
                "relation \"secret_relation_zz\" permission denied",
            )),
        );
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
        assert_hides(&err, LEAKED_RELATION);

        let row_missing = db_error("orders", &DatabaseError::Backend(sqlx::Error::RowNotFound));
        assert_eq!(row_missing.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(row_missing.message.as_ref(), QUERY_FAILED);
        assert_hides(&row_missing, "no rows returned");
    }

    #[test]
    fn internal_error_hides_the_internal_text() {
        let err = db_error(
            "orders",
            &DatabaseError::Internal(format!("invariant failed in {LEAKED_RELATION}")),
        );
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn undefined_table_is_invalid_params_without_the_postgres_message() {
        let err = db_error(
            "orders",
            &DatabaseError::Backend(sqlx_database_error(
                "42P01",
                "relation \"secret_relation_zz\" does not exist",
            )),
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(err.message.as_ref(), "`orders` does not exist");
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn kernel_unique_violation_is_invalid_params_without_the_detail_value() {
        let err = kernel_db_error(
            "orders",
            &KernelError::UniqueViolation {
                constraint: Some("users_email_key".to_owned()),
                detail: Some(UNIQUE_DETAIL.to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message.as_ref(),
            "the value for `email` is already in use"
        );
        assert_hides(&err, DETAIL_VALUE);
    }

    #[test]
    fn kernel_foreign_key_violation_is_invalid_params_without_the_detail_value() {
        let err = kernel_db_error(
            "orders",
            &KernelError::ForeignKeyViolation {
                constraint: Some("fk_owner".to_owned()),
                detail: Some(FK_DETAIL.to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_hides(&err, "8c3e2f1a-1111-2222-3333-444455556666");
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn kernel_not_null_violation_is_invalid_params_without_a_detail_value() {
        let err = kernel_db_error(
            "orders",
            &KernelError::NotNullViolation {
                column: Some("title".to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(err.message.as_ref(), "`title` is required");
        assert_hides(&err, DETAIL_VALUE);
    }

    #[test]
    fn kernel_check_violation_is_invalid_params_without_a_detail_value() {
        let err = kernel_db_error(
            "orders",
            &KernelError::CheckViolation {
                constraint: Some("positive_amount".to_owned()),
            },
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_hides(&err, DETAIL_VALUE);
    }

    #[test]
    fn kernel_backend_error_is_internal_and_hides_the_driver_text() {
        let err = kernel_db_error(
            "orders",
            &KernelError::Sqlx(sqlx_database_error(
                "XX000",
                "relation \"secret_relation_zz\" permission denied",
            )),
        );
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn kernel_internal_error_hides_the_internal_text() {
        let err = kernel_db_error(
            "orders",
            &KernelError::Internal(format!("invariant failed in {LEAKED_RELATION}")),
        );
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn kernel_undefined_table_is_invalid_params_without_the_postgres_message() {
        let err = kernel_db_error(
            "orders",
            &KernelError::Sqlx(sqlx_database_error(
                "42P01",
                "relation \"secret_relation_zz\" does not exist",
            )),
        );
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(err.message.as_ref(), "`orders` does not exist");
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn kernel_unsupported_scheme_is_internal_and_hides_the_scheme() {
        let err = kernel_db_error(
            "orders",
            &KernelError::UnsupportedScheme(LEAKED_RELATION.to_owned()),
        );
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
        assert_hides(&err, LEAKED_RELATION);
    }

    #[test]
    fn registry_not_found_is_invalid_params() {
        let err = registry_error(RegistryError::NotFound);
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        assert!(err.data.is_none());
    }

    #[test]
    fn registry_bound_is_invalid_params_with_the_count_in_data() {
        let err = registry_error(RegistryError::Bound { count: 2 });
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        let data = err.data.expect("bound count carries `data`");
        assert_eq!(data["bound_count"], 2);
    }

    #[test]
    fn registry_validation_is_invalid_params_with_the_full_error_list_in_data() {
        let errors = kernel::validation::ValidationErrors {
            errors: vec![
                kernel::validation::FieldError {
                    field: "name".to_owned(),
                    code: "required",
                    message: "name is required".to_owned(),
                },
                kernel::validation::FieldError {
                    field: "description".to_owned(),
                    code: "max_length",
                    message: "description is too long".to_owned(),
                },
            ],
        };
        let err = registry_error(RegistryError::Validation(errors));
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        let data = err.data.expect("validation errors carry `data`");
        let errors = data["errors"].as_array().expect("errors is an array");
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0]["field"], "name");
        assert_eq!(errors[0]["code"], "required");
        assert_eq!(errors[1]["field"], "description");
    }

    #[test]
    fn registry_constraint_violations_are_invalid_params() {
        for db_err in [
            KernelError::UniqueViolation {
                constraint: Some("metadata_resources_name_key".to_owned()),
                detail: Some(UNIQUE_DETAIL.to_owned()),
            },
            KernelError::ForeignKeyViolation {
                constraint: None,
                detail: Some(FK_DETAIL.to_owned()),
            },
            KernelError::NotNullViolation { column: None },
            KernelError::CheckViolation { constraint: None },
        ] {
            let err = registry_error(RegistryError::Database(db_err));
            assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
            assert_hides(&err, DETAIL_VALUE);
            assert_hides(&err, LEAKED_RELATION);
        }
    }

    #[test]
    fn registry_invalid_json_key_is_invalid_params() {
        let err = registry_error(RegistryError::Database(KernelError::InvalidJsonKey(
            "bad key".to_owned(),
        )));
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }

    #[test]
    fn registry_driver_errors_are_internal_and_hide_the_driver_text() {
        let err = registry_error(RegistryError::Database(KernelError::Internal(format!(
            "invariant failed in {LEAKED_RELATION}"
        ))));
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(err.message.as_ref(), QUERY_FAILED);
        assert_hides(&err, LEAKED_RELATION);

        let missing = registry_error(RegistryError::Database(KernelError::Sqlx(
            sqlx_database_error("42P01", "relation \"secret_relation_zz\" does not exist"),
        )));
        assert_eq!(missing.code, ErrorCode::INVALID_PARAMS);
        assert_eq!(
            missing.message.as_ref(),
            "the requested table does not exist"
        );
        assert_hides(&missing, LEAKED_RELATION);
    }

    #[test]
    fn registry_json_errors_are_internal() {
        // `serde_json::Error` has no public constructor, so produce one the way
        // production code does: a failed `serde_json::from_str`.
        let json_err = serde_json::from_str::<Value>("not json").unwrap_err();
        let err = registry_error(RegistryError::Json(json_err));
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
    }
}
