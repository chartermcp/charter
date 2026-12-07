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
//! Connect, migrate, and the services for resources, fields, webhooks, and records.
//!
//! Callers pass a finished [`ConnectOptions`]. This crate does not read the environment.
//!
//! Background jobs stay in this crate. The worker's context holds [`db::Database`]
//! and [`ledger::Ledger`], and [`v1`] dispatches those jobs, so a separate `queue`
//! crate would depend on this one while this one depended on it.

mod boot;
mod connect;

pub mod csv;
pub mod db;
pub mod jobs;
pub mod ledger;
pub mod registry;
pub mod registry_config;
pub mod v1;

pub use boot::Kernel;
pub use connect::{
    AUTH_USERS_RESOURCE, ConnectOptions, DEFAULT_MAX_CONNECTIONS, Error, Pool, RELATION_JUNCTION_PREFIX,
    RESERVED_TABLE_PREFIX, Result, STANDARD_COLUMNS, connect, is_auth_users_resource, require_postgres_url,
};
