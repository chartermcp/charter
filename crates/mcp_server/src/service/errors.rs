//! Maps [`kernel::db::DatabaseError`] and [`kernel::registry::RegistryError`] onto the
//! [`ErrorData`] shape an MCP client sees.

use kernel::db::DatabaseError;
use kernel::registry::RegistryError;
use rmcp::ErrorData;
use serde_json::{Value, json};

/// Map a port error onto the error the MCP client sees.
///
/// [`kernel::db::safe_table_name`] never fails on a typo'd `table`, so a bad name
/// surfaces as a raw Postgres `Backend` message; passing it through lets the
/// model correct itself.
pub(crate) fn db_error(table: &str, err: &DatabaseError) -> ErrorData {
    match err {
        DatabaseError::InvalidJsonKey(key) => ErrorData::invalid_params(
            format!(
                "{key:?} is not a usable field name: use letters, digits, and underscores, \
                starting with a letter or underscore"
            ),
            None,
        ),
        DatabaseError::ReservedTableName(name) => ErrorData::invalid_params(
            format!("{name:?} is reserved for Charter's own tables; pick another resource name"),
            None,
        ),
        DatabaseError::UniqueViolation { .. }
        | DatabaseError::ForeignKeyViolation { .. }
        | DatabaseError::NotNullViolation { .. }
        | DatabaseError::CheckViolation { .. }
        | DatabaseError::Backend(_)
        | DatabaseError::Internal(_) => {
            ErrorData::internal_error(format!("query against {table:?} failed: {err}"), None)
        }
    }
}

/// Map a [`kernel::registry::RegistryError`] onto the error the MCP client sees.
///
/// Caller mistakes (`NotFound`, `Bound`, `Validation`, and constraint
/// violations) map to `invalid_params`; `Validation` also carries the full
/// failed-check list in `data`, and `Bound` carries the binding count, so the
/// model can fix things in one round trip. Anything else is `internal_error`.
pub(crate) fn registry_error(err: RegistryError) -> ErrorData {
    let message = err.to_string();
    match err {
        RegistryError::Validation(errors) => {
            let details: Vec<Value> = errors
                .errors
                .into_iter()
                .map(|e| json!({ "field": e.field, "code": e.code, "message": e.message }))
                .collect();
            ErrorData::invalid_params(message, Some(json!({ "errors": details })))
        }
        RegistryError::Bound { count } => {
            ErrorData::invalid_params(message, Some(json!({ "bound_count": count })))
        }
        RegistryError::NotFound
        | RegistryError::Database(
            kernel::db::Error::UniqueViolation { .. }
            | kernel::db::Error::ForeignKeyViolation { .. }
            | kernel::db::Error::NotNullViolation { .. }
            | kernel::db::Error::CheckViolation { .. },
        ) => ErrorData::invalid_params(message, None),
        RegistryError::Database(_) | RegistryError::Json(_) => {
            ErrorData::internal_error(message, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use rmcp::model::ErrorCode;
    use serde_json::Value;

    use super::{RegistryError, registry_error};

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
            kernel::db::Error::UniqueViolation {
                constraint: Some("metadata_resources_name_key".to_owned()),
                detail: None,
            },
            kernel::db::Error::ForeignKeyViolation {
                constraint: None,
                detail: None,
            },
            kernel::db::Error::NotNullViolation { column: None },
            kernel::db::Error::CheckViolation { constraint: None },
        ] {
            let err = registry_error(RegistryError::Database(db_err));
            assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        }
    }

    #[test]
    fn registry_unclassified_database_errors_are_internal() {
        let err = registry_error(RegistryError::Database(kernel::db::Error::InvalidJsonKey(
            "bad key".to_owned(),
        )));
        assert_eq!(err.code, ErrorCode::INTERNAL_ERROR);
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
