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
use uuid::Uuid;

/// Discard audit writes and return empty reads. Used by Resource MCP when a
/// real ledger is not attached, and by unit tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLedger;

#[async_trait::async_trait]
impl Ledger for NoopLedger {
    async fn append(&self, record: AppendRecord) -> Result<LedgerRecord> {
        let at = record.at.unwrap_or_else(chrono::Utc::now);
        Ok(LedgerRecord {
            id: Uuid::nil(),
            action: record.action,
            subject: record.subject.and_then(|e| serde_json::to_value(e).ok()),
            object: record.object.and_then(|e| serde_json::to_value(e).ok()),
            scope: record.scope,
            data: record.data.unwrap_or(serde_json::Value::Null),
            context: record.context.unwrap_or(serde_json::Value::Null),
            idempotency_key: record.idempotency_key,
            at,
            created_at: at,
        })
    }

    async fn list(
        &self,
        _filter: &LedgerFilter,
        _limit: i64,
        _offset: i64,
    ) -> Result<Vec<LedgerRecord>> {
        Ok(Vec::new())
    }

    async fn count(&self, _filter: &LedgerFilter) -> Result<i64> {
        Ok(0)
    }

    async fn get(&self, _id: Uuid) -> Result<Option<LedgerRecord>> {
        Ok(None)
    }
}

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
