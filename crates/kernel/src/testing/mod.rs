//! Assertions on JSON:API documents, without a server or Postgres.
//!
//! [`TestResponse`] is Charter's version of rust-framework's `TestResponse`:
//! status, JSON, and validation checks that panic on failure and chain.
//! Build one from a document, or buffer an Axum response with
//! `charter_http::testing::from_response`. This module does not send requests.
//!
//! ```
//! use kernel::testing::TestResponse;
//! use kernel::validation::{FieldError, ValidationErrors};
//!
//! let errors = ValidationErrors {
//!     errors: vec![FieldError {
//!         field: "email".to_owned(),
//!         code: "invalid_email",
//!         message: "must be a valid email address".to_owned(),
//!     }],
//! };
//! TestResponse::from_validation(&errors)
//!     .assert_unprocessable()
//!     .assert_invalid(&["email"]);
//! ```

#![allow(clippy::panic)] // A failed assertion panics at the call site, which is the testing style.

mod json;
mod response;

pub use response::TestResponse;
