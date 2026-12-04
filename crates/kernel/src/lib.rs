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
//! Connect, migrate, and the services for resources, fields, webhooks, and metadata.
//!
//! Callers pass a finished [`ConnectOptions`]. This crate does not read the environment.

mod boot;
mod connect;

pub mod access_token;
pub mod csv_import;
pub mod db;
pub mod jobs;
pub mod ledger;
pub mod registry;
pub mod registry_config;
pub mod types;
pub mod v1;
pub mod validation;

pub use boot::Kernel;
pub use connect::{
    ConnectOptions, DEFAULT_MAX_CONNECTIONS, Error, Pool, RELATION_JUNCTION_PREFIX, RESERVED_TABLE_PREFIX, Result,
    STANDARD_COLUMNS, connect, require_postgres_url,
};
