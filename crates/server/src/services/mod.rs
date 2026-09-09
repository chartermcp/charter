//! Service layer backing the server's handlers: audit logging, authentication,
//! control-plane authorization, resource CRUD, and outbound webhooks.

pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod control_plane;
pub(crate) mod resource;
pub(crate) mod webhook;
