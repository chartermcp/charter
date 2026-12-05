//! Strict JSON input validation shared by every delivery adapter.
//!
//! Parsing and rule aggregation live here. HTTP extractors and `IntoResponse`
//! mapping live in `charter_http::http::jsonapi`.

pub mod codes;
mod db_error;
mod error;
pub mod rules;
mod value;

pub use db_error::{DbFailure, OwnedDbFailure, map_db_failure, parse_key_columns};
pub use error::{
    Document, ErrorDocument, ErrorSource, FieldError, JSONAPI_CONTENT_TYPE, JsonApiError, ParamError, ValidationErrors,
    field_to_pointer, path_to_pointer, resource,
};
pub use value::{apply_declared_validations, canonicalize_rule, validate_named_value};

/// Implemented by request-body types to declare their validation rules.
///
/// Use [`Validator`] inside `validate` to accumulate every failure so the
/// client gets a complete report rather than just the first error.
pub trait Validate {
    fn validate(&self) -> Result<(), ValidationErrors>;
}

/// Builder that accumulates `FieldError`s while a `Validate::validate` body
/// runs, then converts to `Result<(), ValidationErrors>` at the end.
#[derive(Default, Debug)]
pub struct Validator {
    errors: Vec<FieldError>,
}

impl Validator {
    /// Start with no errors recorded.
    pub fn new() -> Self {
        Self::default()
    }

    /// Run `check` against `value`. On failure, attach the error to `field`.
    pub fn check<T, F>(&mut self, field: &str, value: &T, check: F) -> &mut Self
    where
        F: FnOnce(&T) -> Result<(), (&'static str, String)>,
    {
        if let Err((code, message)) = check(value) {
            self.errors.push(FieldError {
                field: field.to_owned(),
                code,
                message,
            });
        }
        self
    }

    /// Push a pre-built error onto the list. Use this when a check spans
    /// multiple fields or requires custom branching.
    pub fn push(&mut self, field: impl Into<String>, code: &'static str, message: impl Into<String>) {
        self.errors.push(FieldError {
            field: field.into(),
            code,
            message: message.into(),
        });
    }

    /// True if no errors have been recorded yet.
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    /// Convert the accumulated errors into a result; `Ok(())` if none were recorded.
    pub fn finish(self) -> Result<(), ValidationErrors> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(ValidationErrors { errors: self.errors })
        }
    }
}
