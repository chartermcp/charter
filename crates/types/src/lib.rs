//! Canonical home for registry input DTOs.
//!
//! Wire-level shapes for creating/updating resources, fields, and
//! permissions, shared by three independent front doors to the registry:
//! the HTTP metadata API, the MCP tool surface, and the YAML config
//! importer. Stays free of any dependency on `db`, `validation`, or any
//! other workspace crate so all three can depend on it without pulling in
//! each other's transitive dependencies. Validation and persistence types
//! stay in `validation::rules` and `db`, applied to these DTOs by the
//! crates that own the request path.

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

mod de;
mod enums;
mod field;
mod permission;
mod resource;

pub use de::some;
pub use enums::{Action, FieldType};
pub use field::{CreateFieldInput, UpdateFieldInput};
pub use permission::{CreatePermissionInput, UpdatePermissionInput};
pub use resource::{CreateResourceInput, UpdateResourceInput};
