//! Generate `OpenAPI` 3.1 documents from the Snaapi registry tables.
//!
//! The bulk of this crate is a pure
//! `(resources, fields, permissions) -> serde_json::Value` function. There
//! is no DB, HTTP, or framework dependency below this lib root — callers
//! load the rows themselves (typically via `db::Resources`/`db::Fields`/
//! `db::Permissions`) and pass them in.
//!
//! ## Typical usage
//!
//! ```ignore
//! use openapi::{build_spec, to_json_bytes, to_yaml_string};
//!
//! let spec = build_spec(&resources, &fields, &permissions, /*include_registry=*/ false);
//! let json: Vec<u8> = to_json_bytes(&spec);
//! let yaml: String = to_yaml_string(&spec);
//! ```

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

mod auth;
mod metadata;
mod schemas;
mod spec;

pub use spec::build_spec;

/// JSON:API media type used by every resource endpoint in the emitted spec.
/// Exposed so handlers that need to send back error documents with the same
/// content-type don't have to duplicate the constant.
pub const JSONAPI_MEDIA_TYPE: &str = schemas::JSONAPI_MEDIA_TYPE;

/// Serialize an `OpenAPI` document to compact JSON bytes. Falls back to
/// `b"{}"` on the (impossible) case of a serialization failure so callers
/// never need to handle the error path.
#[must_use]
pub fn to_json_bytes(spec: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(spec).unwrap_or_else(|_| b"{}".to_vec())
}

/// Serialize an `OpenAPI` document to a YAML string. Uses `serde_yaml_ng`
/// (the maintained successor to `serde_yaml`).
#[must_use]
pub fn to_yaml_string(spec: &serde_json::Value) -> String {
    serde_yaml_ng::to_string(spec).unwrap_or_else(|_| "{}\n".to_owned())
}
