//! Wire DTOs for resources, fields, and permissions.
//!
//! Shared by the HTTP metadata API, the MCP tool surface, and the TOML config
//! importer, along with the range limits in [`limits`].

mod enums;
mod field;
mod ids;
pub mod limits;
mod patch;
mod permission;
mod resource;
mod resource_field;

pub use enums::{Action, FieldType, SqlKind};
pub use field::{CreateFieldInput, UpdateFieldInput};
pub use ids::{FieldId, ResourceId};
pub use patch::Patch;
pub use permission::{CreatePermissionInput, UpdatePermissionInput};
pub use resource::{CreateResourceInput, UpdateResourceInput};
pub use resource_field::{AttachFieldInput, UpdateResourceFieldInput};
