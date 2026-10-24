//! Registry application use cases: one command per module.
//!
//! Handlers, CLI, and MCP should call these (or the existing service façades
//! they wrap) rather than embedding validation rules at the edge.

mod attach_field;
mod create_field;
mod create_permission;
mod create_resource;
mod set_permission;
mod update_resource;

pub use attach_field::attach_field;
pub use create_field::create_field;
pub use create_permission::create_permission;
pub use create_resource::create_resource;
pub use set_permission::update_permission;
pub use update_resource::update_resource;
