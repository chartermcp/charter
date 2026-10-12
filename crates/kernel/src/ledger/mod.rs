//! Append-only audit records behind [`Ledger`].
//!
//! Backed by [`PostgresLedger`] / [`SqliteLedger`], with a read-only HTTP
//! surface ([`routes`]). Writes go through [`Ledger::append`]; records are
//! never updated or deleted. The `metadata_ledger` table comes from
//! [`crate::db::migrate`].

mod activity;
mod error;
mod repository;

pub use activity::{Activity, current_actor, scope_actor};
pub use error::{Error, Result};
pub use repository::{Actor, AppendRecord, Entity, Ledger, LedgerFilter, LedgerRecord};

// Native (sqlx) backends + the read-only HTTP surface.
mod handlers;
mod postgres;
mod sqlite;
pub use postgres::PostgresLedger;
pub use sqlite::SqliteLedger;

use std::sync::Arc;

use crate::Pool;

/// Build a dialect-appropriate [`Ledger`] for `pool`.
#[must_use]
pub fn ledger_for_pool(pool: &Pool, telemetry: otel::Handle) -> Arc<dyn Ledger> {
    match pool {
        Pool::Postgres(pg) => Arc::new(PostgresLedger::new(pg.clone()).with_telemetry(telemetry)),
        Pool::Sqlite(sqlite) => {
            Arc::new(SqliteLedger::new(sqlite.clone()).with_telemetry(telemetry))
        }
    }
}

/// JSON:API `type` and the URL collection segment for ledger records.
pub(crate) const TYPE_NAME: &str = "ledger";

/// Read-only routes for `/ledger` (paginated, filterable list) and
/// `/ledger/{id}` (show). GET only — records are appended programmatically,
/// never over HTTP.
///
/// Intended to be merged under `/registry` by a parent router that owns
/// the admin/setup guards.
pub fn routes<S>() -> axum::Router<S>
where
    Arc<dyn Ledger>: axum::extract::FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    use axum::routing::get;

    axum::Router::new()
        .route("/ledger", get(handlers::index))
        .route("/ledger/{id}", get(handlers::show))
}
