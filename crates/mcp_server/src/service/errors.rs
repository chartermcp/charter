//! Maps [`db::DatabaseError`] and [`registry::RegistryError`] onto the
//! [`ErrorData`] shape an MCP client sees.

use db::DatabaseError;
use registry::RegistryError;
use rmcp::ErrorData;
use serde_json::{Value, json};

/// Map a port error onto the error the MCP client sees.
///
/// A misspelled `table` isn't distinguishable here: [`db::safe_table_name`]
/// coerces any string into an identifier and never fails, so a typo comes back
/// from Postgres as `Backend("… relation \"_typo\" does not exist …")`. Passing
/// that text through is what lets the model correct itself.
pub(crate) fn db_error(table: &str, err: &DatabaseError) -> ErrorData {
    match err {
        DatabaseError::InvalidJsonKey(key) => ErrorData::invalid_params(
            format!(
                "{key:?} is not a usable field name: use letters, digits, and underscores, \
                starting with a letter or underscore"
            ),
            None,
        ),
        DatabaseError::UniqueViolation { .. }
        | DatabaseError::ForeignKeyViolation { .. }
        | DatabaseError::NotNullViolation { .. }
        | DatabaseError::CheckViolation { .. }
        | DatabaseError::Backend(_) => {
            ErrorData::internal_error(format!("query against {table:?} failed: {err}"), None)
        }
    }
}

/// Map a [`registry::RegistryError`] onto the error the MCP client sees.
///
/// `NotFound`, `Validation`, and the four structured `Database` constraint
/// variants are all caller mistakes and come back as `invalid_params`.
/// `Validation` additionally carries the full list of failed checks in
/// `data`, so the model can fix every issue in one round trip instead of one
/// at a time. Anything else — an unclassified backend failure, or a
/// `serde_json` round-trip failure while shaping jsonb — is ours, so it's
/// `internal_error`.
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
        RegistryError::NotFound
        | RegistryError::Database(
            db::Error::UniqueViolation { .. }
            | db::Error::ForeignKeyViolation { .. }
            | db::Error::NotNullViolation { .. }
            | db::Error::CheckViolation { .. },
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
    fn registry_validation_is_invalid_params_with_the_full_error_list_in_data() {
        let errors = validation::ValidationErrors {
            errors: vec![
                validation::FieldError {
                    field: "name".to_owned(),
                    code: "required",
                    message: "name is required".to_owned(),
                },
                validation::FieldError {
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
            db::Error::UniqueViolation {
                constraint: Some("resources_name_key".to_owned()),
                detail: None,
            },
            db::Error::ForeignKeyViolation {
                constraint: None,
                detail: None,
            },
            db::Error::NotNullViolation { column: None },
            db::Error::CheckViolation { constraint: None },
        ] {
            let err = registry_error(RegistryError::Database(db_err));
            assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
        }
    }

    #[test]
    fn registry_unclassified_database_errors_are_internal() {
        let err = registry_error(RegistryError::Database(db::Error::InvalidJsonKey(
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
