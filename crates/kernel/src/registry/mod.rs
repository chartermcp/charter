//! Validation and mutation for the Registry bounded context.
//!
//! The primary aggregate root is a **Resource** together with its field
//! bindings and permissions ([`crate::db::ResourceWithRelations`]). Field
//! definitions are a shared catalog reused across resources — not owned
//! children of one resource.
//!
//! Module layout:
//! - [`resource`] — aggregate ports ([`resource::ResourceRepository`], …)
//! - [`field_catalog`] — shared field-definition ports
//! - `resources` / `fields` / `permissions` / `resource_fields` — validate-then-persist services
//!
//! Called by the HTTP metadata API, the MCP tool surface, and the config
//! importer so validation rules don't drift between them. Shape checks live
//! in [`rules`] and the `validate_shape` / `validate_*` entry points on each
//! service; do not add parallel validators in adapters.
//!
//! Does not implement `crate::validation::Validate` for `crate::types::*` DTOs (orphan
//! rule); instead each entity type exposes methods that run the same
//! `crate::validation::rules::*` checks directly.

pub mod application;
mod audit;
pub mod authz;
pub mod field_catalog;
mod fields;
mod permissions;
pub mod relation_provision;
pub mod resource;
mod resource_fields;
mod resources;
pub mod rules;
pub mod values;

pub use application::{
    attach_field, create_field, create_permission, create_resource, update_permission,
    update_resource,
};
pub use audit::RegistryAction;
pub use field_catalog::{FieldCatalog, field_id_from_str};
pub use fields::Fields;
pub use permissions::Permissions;
pub use resource::{BindingRepository, PermissionRepository, ResourceRepository};
pub use resource_fields::ResourceFields;
pub use resources::Resources;

/// Error produced by the registry layer.
///
/// Shaped 1:1 with the HTTP surface's `MetadataError` so the conversion
/// there is a lossless match.
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("resource not found")]
    NotFound,
    #[error("field is bound to {count} resource(s); detach it first")]
    Bound { count: u64 },
    #[error(transparent)]
    Validation(#[from] crate::validation::ValidationErrors),
    #[error(transparent)]
    Database(#[from] crate::db::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::{FieldError, ValidationErrors};

    fn json_error() -> serde_json::Error {
        serde_json::from_str::<i32>("not json").unwrap_err()
    }

    #[test]
    fn not_found_displays_fixed_message() {
        let err = RegistryError::NotFound;
        assert_eq!(err.to_string(), "resource not found");
    }

    #[test]
    fn bound_display_reports_the_binding_count() {
        let err = RegistryError::Bound { count: 3 };
        assert_eq!(
            err.to_string(),
            "field is bound to 3 resource(s); detach it first"
        );
    }

    #[test]
    fn validation_display_delegates_to_validation_errors() {
        let validation_err = ValidationErrors {
            errors: vec![FieldError {
                field: "name".to_string(),
                code: "required",
                message: "name is required".to_string(),
            }],
        };
        let expected = validation_err.to_string();
        let err = RegistryError::Validation(validation_err);
        assert_eq!(err.to_string(), expected);
    }

    #[test]
    fn database_display_delegates_to_db_error() {
        let db_err = crate::db::Error::Internal("connection pool exhausted".to_string());
        let expected = db_err.to_string();
        let err = RegistryError::Database(db_err);
        assert_eq!(err.to_string(), expected);
    }

    #[test]
    fn json_display_delegates_to_serde_json_error() {
        let json_err = json_error();
        let expected = json_err.to_string();
        let err = RegistryError::Json(json_err);
        assert_eq!(err.to_string(), expected);
    }

    #[test]
    fn validation_errors_convert_into_validation_variant() {
        let validation_err = ValidationErrors {
            errors: vec![FieldError {
                field: "email".to_string(),
                code: "invalid",
                message: "email is invalid".to_string(),
            }],
        };
        let err: RegistryError = validation_err.into();
        assert!(matches!(err, RegistryError::Validation(_)));
    }

    #[test]
    fn db_error_converts_into_database_variant() {
        let db_err = crate::db::Error::Internal("boom".to_string());
        let err: RegistryError = db_err.into();
        assert!(matches!(err, RegistryError::Database(_)));
    }

    #[test]
    fn serde_json_error_converts_into_json_variant() {
        let err: RegistryError = json_error().into();
        assert!(matches!(err, RegistryError::Json(_)));
    }

    #[test]
    fn validation_variant_round_trips_the_field_error_list() {
        let original = vec![
            FieldError {
                field: "name".to_string(),
                code: "required",
                message: "name is required".to_string(),
            },
            FieldError {
                field: "relations.resource".to_string(),
                code: "not_found",
                message: "related resource does not exist".to_string(),
            },
        ];
        let validation_err = ValidationErrors {
            errors: original.clone(),
        };

        let err: RegistryError = validation_err.into();
        let RegistryError::Validation(round_tripped) = err else {
            panic!("expected Validation variant");
        };

        assert_eq!(round_tripped.errors.len(), original.len());
        for (got, want) in round_tripped.errors.iter().zip(original.iter()) {
            assert_eq!(got.field, want.field);
            assert_eq!(got.code, want.code);
            assert_eq!(got.message, want.message);
        }
    }
}
