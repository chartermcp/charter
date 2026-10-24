//! Append-only audit records behind [`Ledger`].
//!
//! Backed by [`PostgresLedger`] / [`SqliteLedger`]. Writes go through
//! [`Ledger::append`]; records are never updated or deleted. The read-only
//! HTTP surface lives in `server::handlers::ledger`. The `metadata_ledger`
//! table comes from [`crate::db::migrate`].

mod activity;
mod error;
mod repository;

pub use activity::{Activity, current_actor, scope_actor};
pub use error::{Error, Result};
pub use repository::{AppendRecord, AuditSubject, Entity, Ledger, LedgerFilter, LedgerRecord};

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
