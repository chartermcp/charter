//! Strict JSON input validation for the HTTP API.
//!
//! Parsing always happens; validation is opt-in via which extractor a handler
//! declares:
//!
//! 1. **Parsing**: deserialize a request body into a typed `T`. Unknown fields
//!    are silently dropped (serde's default), so callers receive only the
//!    declared keys — the "drop extra fields" guarantee. Both extractors run
//!    this step, mapping any failure to a uniform JSON:API error envelope
//!    (`400`/`415`/`422`).
//! 2. **Validation**: run `T::validate()` to enforce business rules
//!    (non-empty, max length, valid identifier, valid URL, …) and aggregate
//!    every failure into a structured `ValidationErrors`. This step is
//!    optional — it only runs for handlers that use `Valid<T>`.
//!
//! Use the [`Valid`] extractor when `T::validate()` can run synchronously
//! against the request body alone. Use [`Parsed`] when validation has been
//! moved elsewhere — e.g. because it needs to read the database first — and
//! the handler just wants a well-formed, typed body.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod error;
mod extractor;
pub mod rules;

pub use error::{
    Document, ErrorDocument, ErrorSource, FieldError, JSONAPI_CONTENT_TYPE, JsonApiError,
    ParamError, ValidationErrors, resource,
};
pub use extractor::{Parsed, Valid};

/// Implemented by request-body types to declare their validation rules.
///
/// Use the [`Validator`] helper inside the body to accumulate every failure
/// before returning, so the client gets a complete report rather than the
/// first error.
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
    pub fn push(
        &mut self,
        field: impl Into<String>,
        code: &'static str,
        message: impl Into<String>,
    ) {
        self.errors.push(FieldError {
            field: field.into(),
            code,
            message: message.into(),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn finish(self) -> Result<(), ValidationErrors> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(ValidationErrors {
                errors: self.errors,
            })
        }
    }
}
