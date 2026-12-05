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
//! Domain types, shared validation, and access-token claims.
//!
//! Persistence, the registry, the job queue, and the `/v1` records service
//! live in `database`. This crate does not read the environment.

pub mod access_token;
pub mod testing;
pub mod types;
pub mod validation;
