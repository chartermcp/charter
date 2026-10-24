//! Resource aggregate: root row, field bindings, and permissions.
//!
//! The validate-then-persist services remain in the parent `registry` module
//! for stable import paths; persistence contracts live in [`ports`].

pub mod ports;

pub use ports::{BindingRepository, PermissionRepository, ResourceRepository};
