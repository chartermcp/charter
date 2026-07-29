//! The shared validation + mutation layer for registry resources, fields,
//! and permissions.
//!
//! Three independent front doors write to the registry: the HTTP metadata
//! API (`crates/server/src/handlers/metadata`), the MCP tool surface
//! (`crates/mcp_server`), and the YAML/TOML config importer (`crates/config`).
//! Validation used to live inline in the HTTP handlers only, which meant MCP
//! had no schema-write tools and config import validated nothing before
//! upserting. This crate is the one code path all three call — `Resources`,
//! `Fields`, and `Permissions` each wrap the matching `db` repository,
//! validate the incoming `types::*Input` DTO, shape it into the repository's
//! input type (including the jsonb translation `enum_values`/`validations`/
//! `fields`/`filters`/`checks` need), and persist. A rule change lands for
//! all three callers at once instead of drifting between an HTTP-only copy
//! and whatever MCP/config would otherwise reinvent.
//!
//! This crate deliberately does **not** implement `validation::Validate` for
//! the `types::*` DTOs. `Validate` lives in `validation`, and `CreateFieldInput`
//! etc. live in `types` — neither the trait nor the types are local to this
//! crate, so the orphan rule forbids the impl here. Instead, each entity type
//! (`Resources`, `Fields`, `Permissions`) exposes plain methods that build a
//! `validation::Validator` and run the same `validation::rules::*` checks a
//! `Validate` impl would, just invoked directly rather than through the
//! trait.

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
/// Deliberately shaped 1:1 with the HTTP surface's `MetadataError`
/// (`crates/server/src/handlers/metadata/error.rs`) so the conversion there
/// is a lossless match and its JSON:API rendering — which
/// `tests/tests/metadata_registry.rs` pins byte-for-byte — stays untouched
/// once the handlers are migrated onto this crate.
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
