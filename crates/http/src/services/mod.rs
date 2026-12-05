//! Service layer backing the server's handlers: audit logging, authentication,
//! control-plane authorization, outbound webhooks, and mail.

pub(crate) mod auth;
pub(crate) mod control_plane;
pub(crate) mod lifecycle_bus;
pub(crate) mod mail;
pub(crate) mod orgs;
pub(crate) mod webhook;
