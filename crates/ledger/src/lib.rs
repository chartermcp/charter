//! Ledger bounded context: a simple, append-only audit-record store behind
//! the [`Ledger`] port, backed by [`PostgresLedger`] plus a read-only HTTP
//! surface ([`routes`]). Writes go through [`Ledger::append`]; records are
//! never updated or deleted. The crate never opens a connection itself — the
//! composition root applies [`STATEMENTS`] via `db::ensure_schema`.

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

mod error;
mod repository;
mod schema;

pub use error::{Error, Result};
pub use repository::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord};
pub use schema::{DROP_STATEMENTS, INDEXES, SCHEMA, STATEMENTS};

// Native (sqlx) Postgres backend + the read-only HTTP surface.
mod handlers;
mod postgres;
pub use postgres::PostgresLedger;

/// JSON:API `type` and the URL collection segment for ledger records.
pub(crate) const TYPE_NAME: &str = "ledger";

/// Read-only routes for `/ledger` (paginated, filterable list) and
/// `/ledger/{id}` (show). GET only — records are appended programmatically,
/// never over HTTP.
///
/// Intended to be merged under `/v1/metadata` by a parent router that owns
/// the admin/setup guards.
pub fn routes<S>() -> axum::Router<S>
where
    kernel::Pool: axum::extract::FromRef<S>,
    otel::Handle: axum::extract::FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    use axum::routing::get;

    axum::Router::new()
        .route("/ledger", get(handlers::index))
        .route("/ledger/{id}", get(handlers::show))
}
