//! Request middleware: the dynamic `resource_context` loader (data plane) and
//! the `require_admin` gate (registry plane).

pub(crate) mod authenticate;
pub(crate) mod require_admin;
pub(crate) mod resource_context;
