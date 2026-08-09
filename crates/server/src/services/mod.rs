//! Service layer backing the server's handlers: audit logging, authentication,
//! resource CRUD, and outbound webhooks.

pub(crate) mod admin;
pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod resource;
pub(crate) mod webhook;
