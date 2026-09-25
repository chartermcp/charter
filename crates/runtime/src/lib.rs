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
//! `/v1` data plane as one Tower [`Service`](tower_service::Service).
//!
//! A request is meant to become **one** Postgres statement that joins
//! registry + permissions + the resource data table. This crate is a scaffold:
//! [`Runtime`] accepts HTTP and returns `501` until that statement is wired.
//!
//! Service shape follows the Tower leaf-service idiom (clone-and-replace in
//! `call`, named [`ResponseFuture`], readiness via `poll_ready`). Auth is
//! *not* a wrapping [`Layer`](https://docs.rs/tower/latest/tower/trait.Layer.html)
//! here — role and row scope bind into that single SQL statement instead.

mod future;
mod service;
mod sql;

pub use future::ResponseFuture;
pub use service::Runtime;
pub use sql::LIST_SQL_SKETCH;
