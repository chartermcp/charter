//! SQLite-backed [`Ledger`] (sqlx).
//!
//! Mirrors [`crate::ledger::PostgresLedger`] with TEXT/JSON1-friendly SQL: no
//! `$n::text` casts, and `now()` replaced by a bound RFC3339 timestamp.

use std::time::Instant;

use chrono::Utc;
use otel::{DbOperation, DbQueryMetric};
use serde_json::Value;
use sqlx::{AssertSqlSafe, SqlitePool};
use uuid::Uuid;

use crate::ledger::error::{Error, Result};
use crate::ledger::repository::{
    AppendRecord, COLUMNS, Ledger, LedgerFilter, LedgerRecord, SQLITE_FILTER_CLAUSE, empty_object,
    merge_context, optional_entity,
};

const TABLE: &str = "ledger";

const fn error_kind(err: &Error) -> &'static str {
    match err {
        Error::NotFound => "not_found",
        Error::Serialize(_) => "serialize",
        Error::Backend(_) => "backend",
    }
}

/// Append-only audit-record store backed by SQLite via sqlx. Cheap to clone.
#[derive(Debug, Clone)]
pub struct SqliteLedger {
    pool: SqlitePool,
    enrich: Value,
    telemetry: otel::Handle,
}

impl SqliteLedger {
    /// Wrap a pool with no enrichment and a no-op telemetry handle.
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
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

    fn span(&self, operation: DbOperation, sql: &str) -> otel::Scope {
        let scope = self.telemetry.db_span(operation, Some(TABLE));
        if self.telemetry.capture_sql() {
            scope.db_statement(sql);
        }
        scope
    }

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
impl Ledger for SqliteLedger {
    async fn append(&self, record: AppendRecord) -> Result<LedgerRecord> {
        let id = Uuid::new_v4();
        let subject = optional_entity(record.subject)?;
        let object = optional_entity(record.object)?;
        let data = record.data.unwrap_or_else(empty_object);
        let context = merge_context(&self.enrich, record.context);
        let at = record.at.unwrap_or_else(Utc::now);

        let sql = format!(
            "INSERT INTO metadata_ledger
                (id, action, subject, object, scope, data, context, idempotency_key, at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (idempotency_key) DO NOTHING
             RETURNING {COLUMNS}"
        );
        let scope = self.span(DbOperation::Insert, &sql);
        let started = Instant::now();
        let inserted: Result<Option<LedgerRecordRow>> = scope
            .run(async {
                let row = sqlx::query_as::<_, LedgerRecordRow>(AssertSqlSafe(sql))
                    .bind(id.to_string())
                    .bind(&record.action)
                    .bind(json_text(subject.as_ref())?)
                    .bind(json_text(object.as_ref())?)
                    .bind(json_text(record.scope.as_ref())?)
                    .bind(serde_json::to_string(&data).map_err(Error::Serialize)?)
                    .bind(serde_json::to_string(&context).map_err(Error::Serialize)?)
                    .bind(&record.idempotency_key)
                    .bind(at.to_rfc3339())
                    .fetch_optional(&self.pool)
                    .await?;
                Ok(row)
            })
            .await;
        self.finish(&scope, DbOperation::Insert, started, &inserted, |row| {
            u64::from(row.is_some())
        });

        if let Some(row) = inserted? {
            return row.into_record();
        }

        // `DO NOTHING` returns no row only when the idempotency key
        // collided; fetch the original so the append stays idempotent.
        let sql = format!("SELECT {COLUMNS} FROM metadata_ledger WHERE idempotency_key = $1");
        let scope = self.span(DbOperation::Select, &sql);
        let started = Instant::now();
        let existing: Result<LedgerRecordRow> = scope
            .run(async {
                let row = sqlx::query_as::<_, LedgerRecordRow>(AssertSqlSafe(sql))
                    .bind(&record.idempotency_key)
                    .fetch_one(&self.pool)
                    .await?;
                Ok(row)
            })
            .await;
        self.finish(&scope, DbOperation::Select, started, &existing, |_| 1);
        existing?.into_record()
    }

    async fn list(
        &self,
        filter: &LedgerFilter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LedgerRecord>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM metadata_ledger {SQLITE_FILTER_CLAUSE}
             ORDER BY at DESC, id DESC
             LIMIT $4 OFFSET $5"
        );
        let scope = self.span(DbOperation::Select, &sql);
        let started = Instant::now();
        let out: Result<Vec<LedgerRecordRow>> = scope
            .run(async {
                let rows = sqlx::query_as::<_, LedgerRecordRow>(AssertSqlSafe(sql))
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
        out?.into_iter().map(LedgerRecordRow::into_record).collect()
    }

    async fn count(&self, filter: &LedgerFilter) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM metadata_ledger {SQLITE_FILTER_CLAUSE}");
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
        let out: Result<Option<LedgerRecordRow>> = scope
            .run(async {
                let row = sqlx::query_as::<_, LedgerRecordRow>(AssertSqlSafe(sql))
                    .bind(id.to_string())
                    .fetch_optional(&self.pool)
                    .await?;
                Ok(row)
            })
            .await;
        self.finish(&scope, DbOperation::Select, started, &out, |row| {
            u64::from(row.is_some())
        });
        match out? {
            Some(row) => Ok(Some(row.into_record()?)),
            None => Ok(None),
        }
    }
}

fn json_text(value: Option<&Value>) -> Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(v) => Ok(Some(serde_json::to_string(v).map_err(Error::Serialize)?)),
    }
}

#[derive(Debug, sqlx::FromRow)]
struct LedgerRecordRow {
    id: String,
    action: String,
    subject: Option<String>,
    object: Option<String>,
    scope: Option<String>,
    data: String,
    context: String,
    idempotency_key: Option<String>,
    at: String,
    created_at: String,
}

impl LedgerRecordRow {
    fn into_record(self) -> Result<LedgerRecord> {
        Ok(LedgerRecord {
            id: Uuid::parse_str(&self.id)
                .map_err(|err| Error::Backend(format!("invalid ledger id `{}`: {err}", self.id)))?,
            action: self.action,
            subject: parse_optional_json(self.subject)?,
            object: parse_optional_json(self.object)?,
            scope: parse_optional_json(self.scope)?,
            data: serde_json::from_str(&self.data).map_err(Error::Serialize)?,
            context: serde_json::from_str(&self.context).map_err(Error::Serialize)?,
            idempotency_key: self.idempotency_key,
            at: parse_dt(&self.at)?,
            created_at: parse_dt(&self.created_at)?,
        })
    }
}

fn parse_optional_json(raw: Option<String>) -> Result<Option<Value>> {
    match raw {
        None => Ok(None),
        Some(s) => Ok(Some(serde_json::from_str(&s).map_err(Error::Serialize)?)),
    }
}

fn parse_dt(s: &str) -> Result<chrono::DateTime<Utc>> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.fZ")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f"))
                .map(|naive| naive.and_utc())
        })
        .map_err(|err| Error::Backend(format!("invalid ledger timestamp `{s}`: {err}")))
}
