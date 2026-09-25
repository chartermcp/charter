//! Native sqlx [`Ledger`] backend.
//!
//! Wraps a [`crate::Pool`] and runs the shared ledger SQL via `sqlx`, built
//! from the shared [`COLUMNS`]/[`FILTER_CLAUSE`] consts.

use std::time::Instant;

use otel::{DbOperation, DbQueryMetric};
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::ledger::error::{Error, Result};
use crate::ledger::repository::{
    AppendRecord, COLUMNS, FILTER_CLAUSE, Ledger, LedgerFilter, LedgerRecord, empty_object,
    merge_context, optional_entity,
};

/// The table every statement in this backend touches, as the `db.sql.table`
/// span/metric tag.
const TABLE: &str = "ledger";

/// A short, stable discriminator for an [`Error`], used as the
/// `exception.type` tag on a failed span (not the full `Display` message,
/// which is high-cardinality). Mirrors `db::postgres::error_kind`.
const fn error_kind(err: &Error) -> &'static str {
    match err {
        Error::NotFound => "not_found",
        Error::Serialize(_) => "serialize",
        Error::Backend(_) => "backend",
    }
}

/// Append-only audit-record store backed by Postgres via sqlx. Cheap to
/// clone. Telemetry does nothing until a caller chains
/// [`with_telemetry`](PostgresLedger::with_telemetry).
#[derive(Debug, Clone)]
pub struct PostgresLedger {
    pool: PgPool,
    enrich: Value,
    telemetry: otel::Handle,
}

impl PostgresLedger {
    /// Wrap a pool with no enrichment and a no-op telemetry handle.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            enrich: Value::Null,
            telemetry: otel::noop(),
        }
    }

    /// Context merged into every appended record; the record's own `context`
    /// keys win. Pass a JSON object.
    #[must_use]
    pub fn with_enrich(mut self, enrich: Value) -> Self {
        self.enrich = enrich;
        self
    }

    /// Attach a telemetry handle, replacing the default no-op one.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: otel::Handle) -> Self {
        self.telemetry = telemetry;
        self
    }

    /// Open a `db.{operation}` span for a statement about to run.
    fn span(&self, operation: DbOperation, sql: &str) -> otel::Scope {
        let scope = self.telemetry.db_span(operation, Some(TABLE));
        if self.telemetry.capture_sql() {
            scope.db_statement(sql);
        }
        scope
    }

    /// Close out a statement: tag the span with the row count or the
    /// failure, then emit the `charter.db.*` pair.
    fn finish<T>(
        &self,
        scope: &otel::Scope,
        operation: DbOperation,
        started: Instant,
        out: &Result<T>,
        rows: impl FnOnce(&T) -> u64,
    ) {
        match out {
            Ok(value) => {
                scope.db_rows(rows(value));
            }
            Err(err) => {
                scope.error(error_kind(err), &err.to_string());
            }
        }
        self.telemetry.record_db_query(&DbQueryMetric {
            operation,
            table: Some(TABLE),
            duration: started.elapsed(),
        });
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
            "INSERT INTO metadata_ledger
                (action, subject, object, scope, data, context, idempotency_key, at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, COALESCE($8, now()))
             ON CONFLICT (idempotency_key) DO NOTHING
             RETURNING {COLUMNS}"
        );
        let scope = self.span(DbOperation::Insert, &sql);
        let started = Instant::now();
        let inserted: Result<Option<LedgerRecord>> = scope
            .run(async {
                let row = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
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
                Ok(row)
            })
            .await;
        self.finish(&scope, DbOperation::Insert, started, &inserted, |row| {
            u64::from(row.is_some())
        });

        if let Some(row) = inserted? {
            return Ok(row);
        }

        // `DO NOTHING` returns no row only when the idempotency key
        // collided; fetch the original so the append stays idempotent.
        let sql = format!("SELECT {COLUMNS} FROM metadata_ledger WHERE idempotency_key = $1");
        let scope = self.span(DbOperation::Select, &sql);
        let started = Instant::now();
        let existing: Result<LedgerRecord> = scope
            .run(async {
                let row = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
                    .bind(&record.idempotency_key)
                    .fetch_one(&self.pool)
                    .await?;
                Ok(row)
            })
            .await;
        self.finish(&scope, DbOperation::Select, started, &existing, |_| 1);
        existing
    }

    async fn list(
        &self,
        filter: &LedgerFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LedgerRecord>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM metadata_ledger {FILTER_CLAUSE}
             ORDER BY at DESC, id DESC
             LIMIT $4 OFFSET $5"
        );
        let scope = self.span(DbOperation::Select, &sql);
        let started = Instant::now();
        let out: Result<Vec<LedgerRecord>> = scope
            .run(async {
                let rows = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
                    .bind(&filter.action)
                    .bind(&filter.subject_type)
                    .bind(&filter.subject_id)
                    .bind(limit)
                    .bind(offset)
                    .fetch_all(&self.pool)
                    .await?;
                Ok(rows)
            })
            .await;
        self.finish(&scope, DbOperation::Select, started, &out, |rows| {
            u64::try_from(rows.len()).unwrap_or(u64::MAX)
        });
        out
    }

    async fn count(&self, filter: &LedgerFilter) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM metadata_ledger {FILTER_CLAUSE}");
        let scope = self.span(DbOperation::Count, &sql);
        let started = Instant::now();
        let out: Result<i64> = scope
            .run(async {
                let (total,): (i64,) = sqlx::query_as(AssertSqlSafe(sql))
                    .bind(&filter.action)
                    .bind(&filter.subject_type)
                    .bind(&filter.subject_id)
                    .fetch_one(&self.pool)
                    .await?;
                Ok(total)
            })
            .await;
        self.finish(&scope, DbOperation::Count, started, &out, |_| 1);
        out
    }

    async fn get(&self, id: Uuid) -> Result<Option<LedgerRecord>> {
        let sql = format!("SELECT {COLUMNS} FROM metadata_ledger WHERE id = $1");
        let scope = self.span(DbOperation::Select, &sql);
        let started = Instant::now();
        let out: Result<Option<LedgerRecord>> = scope
            .run(async {
                let row = sqlx::query_as::<_, LedgerRecord>(AssertSqlSafe(sql))
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?;
                Ok(row)
            })
            .await;
        self.finish(&scope, DbOperation::Select, started, &out, |row| {
            u64::from(row.is_some())
        });
        out
    }
}
