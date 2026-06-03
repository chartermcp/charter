//! Ledger bounded context: a simple, append-only audit-record store on Postgres.
//!
//! Writes go through [`Ledger::append`], which stores an immutable
//! [`AppendRecord`] (action + optional subject/object/scope/data/context) as a
//! [`LedgerRecord`], with flexible fields kept as jsonb. Records are never
//! updated or deleted. The read side is a deliberately small HTTP surface — a
//! paginated, filterable list and a single-record show, mounted via [`routes`];
//! there are no write endpoints.
//!
//! Depends only on infrastructure crates ([`kernel`], `validation`, `axum`),
//! never on sibling domain crates. The schema is exposed as plain `&str` consts
//! ([`STATEMENTS`]); the crate never opens a connection itself — the
//! composition root applies them, e.g.
//! `db::ensure_schema(&pool, &[ledger::STATEMENTS])`.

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

use axum::Router;
use axum::extract::FromRef;
use axum::routing::get;
use kernel::Pool;

mod error;
mod handlers;
mod repository;
mod schema;

pub use error::{Error, Result};
pub use repository::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord};
pub use schema::{DROP_STATEMENTS, INDEXES, SCHEMA, STATEMENTS};

/// JSON:API `type` and the URL collection segment for ledger records.
pub(crate) const TYPE_NAME: &str = "ledger";

/// Read-only routes for `/ledger` and `/ledger/{id}`.
///
/// Generic over any router state a [`kernel::Pool`] can be extracted from.
/// Intended to be merged under `/v1/metadata` by a parent router that owns the
/// admin/setup guards.
///
/// Routes (GET only — records are appended programmatically, never over HTTP):
///   - `/ledger` — list; paginated (`?_limit=`, `?_offset=`) and filterable
///     (`?action=`, `?subject_type=`, `?subject_id=`)
///   - `/ledger/{id}` — show one record
pub fn routes<S>() -> Router<S>
where
    Pool: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/ledger", get(handlers::index))
        .route("/ledger/{id}", get(handlers::show))
}
