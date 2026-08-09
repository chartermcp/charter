//! Wire-level DTOs for creating/updating resources, fields, and permissions,
//! shared by the HTTP metadata API, the MCP tool surface, and the YAML
//! config importer. Kept free of `db`/`validation` dependencies so all three
//! can depend on this crate without pulling in each other's dependencies.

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
