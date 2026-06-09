//! Native sqlx [`Ledger`] backend.
//!
//! Wraps a [`kernel::Pool`] and runs the shared ledger SQL via `sqlx`. The SQL
//! mirrors the [`crate::CloudflareLedger`] backend statement-for-statement (same
//! [`COLUMNS`]/[`FILTER_CLAUSE`]); only the driver differs.

use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::error::Result;
use crate::repository::{
    AppendRecord, COLUMNS, FILTER_CLAUSE, Ledger, LedgerFilter, LedgerRecord, empty_object,
    merge_context, optional_entity,
};

/// Append-only audit-record store backed by Postgres via sqlx.
///
/// Cheap to clone (wraps a [`kernel::Pool`]). Optionally carries `enrich` data
/// merged under the `context` of every appended record (e.g. service name,
/// environment) — set it once with [`PostgresLedger::with_enrich`].
#[derive(Debug, Clone)]
pub struct PostgresLedger {
    pool: PgPool,
    enrich: Value,
}

impl PostgresLedger {
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            enrich: Value::Null,
        }
    }

    /// Context merged into every appended record. The record's own `context`
    /// keys win over `enrich` keys. Pass a JSON object.
    #[must_use]
    pub fn with_enrich(mut self, enrich: Value) -> Self {
        self.enrich = enrich;
        self
    }
}

#[async_trait::async_trait]
impl Ledger for PostgresLedger {
    async fn append(&self, record: AppendRecord) -> Result<LedgerRecord> {
        let subject = optional_entity(record.subject)?;
        let object = optional_entity(record.object)?;
        let data = record.data.unwrap_or_else(empty_object);
        let context = merge_context(&self.enrich, record.context);

        let sql = format!(
            "INSERT INTO ledger
                (action, subject, object, scope, data, context, idempotency_key, at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, COALESCE($8, now()))
             ON CONFLICT (idempotency_key) DO NOTHING
             RETURNING {COLUMNS}"
        );
        let inserted = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(&record.action)
            .bind(&subject)
            .bind(&object)
            .bind(&record.scope)
            .bind(&data)
            .bind(&context)
            .bind(&record.idempotency_key)
            .bind(record.at)
            .fetch_optional(&self.pool)
            .await?;

        if let Some(row) = inserted {
            return Ok(row);
        }

        // `DO NOTHING` returns no row only when the idempotency key collided;
        // fetch the original so the append stays idempotent.
        let sql = format!("SELECT {COLUMNS} FROM ledger WHERE idempotency_key = $1");
        let existing = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(&record.idempotency_key)
            .fetch_one(&self.pool)
            .await?;
        Ok(existing)
    }

    async fn list(
        &self,
        filter: &LedgerFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LedgerRecord>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM ledger {FILTER_CLAUSE}
             ORDER BY at DESC, id DESC
             LIMIT $4 OFFSET $5"
        );
        let rows = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(&filter.action)
            .bind(&filter.subject_type)
            .bind(&filter.subject_id)
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    async fn count(&self, filter: &LedgerFilter) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM ledger {FILTER_CLAUSE}");
        let (total,): (i64,) = sqlx::query_as(AssertSqlSafe(sql))
            .bind(&filter.action)
            .bind(&filter.subject_type)
            .bind(&filter.subject_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(total)
    }

    async fn get(&self, id: Uuid) -> Result<Option<LedgerRecord>> {
        let sql = format!("SELECT {COLUMNS} FROM ledger WHERE id = $1");
        let row = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }
}
