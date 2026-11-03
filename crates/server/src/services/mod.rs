//! Service layer backing the server's handlers: audit logging, authentication,
//! control-plane authorization, and outbound webhooks.

pub(crate) mod auth;
pub(crate) mod control_plane;
pub(crate) mod lifecycle_bus;
pub(crate) mod webhook;
