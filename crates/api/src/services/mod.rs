//! Service layer: each service composes the existing `db`-crate repositories
//! (and the ledger/queue ports) behind a small API the handlers call. The
//! `handler → Service → repositories` split keeps HTTP concerns in the handlers
//! and business logic here.

pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod field;
pub(crate) mod install;
pub(crate) mod permission;
pub(crate) mod registry_resource;
pub(crate) mod resource;
pub(crate) mod webhook;
