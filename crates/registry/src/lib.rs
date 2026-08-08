//! Shared validation + mutation layer for registry resources, fields, and
//! permissions, called by the HTTP metadata API, the MCP tool surface, and
//! the config importer so validation rules don't drift between them.
//!
//! Does not implement `validation::Validate` for `types::*` DTOs (orphan
//! rule); instead each entity type exposes methods that run the same
//! `validation::rules::*` checks directly.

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

mod fields;
mod permissions;
mod resources;
pub mod rules;

pub use fields::Fields;
pub use permissions::Permissions;
pub use resources::Resources;

/// Error produced by the registry layer.
///
/// Shaped 1:1 with the HTTP surface's `MetadataError` so the conversion
/// there is a lossless match.
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("resource not found")]
    NotFound,
    #[error(transparent)]
    Validation(#[from] validation::ValidationErrors),
    #[error(transparent)]
    Database(#[from] db::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
