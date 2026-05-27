//! CSV import staging tables.
//!
//! `csv_imports` is the parent row created when a `POST /v1/{resource}/import`
//! request passes validation. `csv_import_rows` holds one row per validated
//! CSV row in JSONB form; the queue worker reads them in slices of ≤10 and
//! inserts them into the target resource table.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::Result;

/// Lifecycle of a `csv_imports` row.
///
/// Stored as a Postgres `text` value to keep the schema script free of custom
/// enum types and to make ad-hoc inspection easy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsvImportStatus {
    /// Created but no jobs claimed yet.
    Pending,
    /// At least one job is running.
    Running,
    /// All rows inserted successfully.
    Succeeded,
    /// Some rows failed; others succeeded.
    Partial,
    /// Every row failed.
    Failed,
    /// Operator cancelled the batch.
    Cancelled,
}

impl CsvImportStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Per-row insert outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsvImportRowStatus {
    Pending,
    Inserted,
    Failed,
}

impl CsvImportRowStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Inserted => "inserted",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct CsvImportRun {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub batch_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub total_rows: i32,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct CsvImportRow {
    pub id: Uuid,
    pub import_id: Uuid,
    pub row_index: i32,
    pub payload: serde_json::Value,
    pub status: String,
    pub error: Option<String>,
    pub inserted_record_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateCsvImport {
    pub resource_id: Uuid,
    pub created_by: Option<Uuid>,
    pub total_rows: i32,
}

#[derive(Debug, Clone)]
pub struct CreateCsvImportRow {
    pub row_index: i32,
    pub payload: serde_json::Value,
}

/// Update applied to a `csv_import_rows` row after the worker tries the
/// insert. `inserted_record_id` is set only when `status = Inserted`.
#[derive(Debug, Clone)]
pub struct CsvImportRowUpdate {
    pub status: CsvImportRowStatus,
    pub error: Option<String>,
    pub inserted_record_id: Option<Uuid>,
}

/// Filter for `CsvImportRows::list`.
#[derive(Debug, Clone, Default)]
pub struct CsvImportRowsFilter {
    pub import_id: Option<Uuid>,
    pub ids: Option<Vec<Uuid>>,
    pub status: Option<CsvImportRowStatus>,
}

#[derive(Debug, Clone)]
pub struct CsvImports {
    pool: PgPool,
}

impl CsvImports {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Insert a parent `csv_imports` row inside an existing transaction. The
    /// handler creates the run, the rows, and dispatches the batch in one
    /// transaction so a worker never sees a half-populated import.
    pub async fn create_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        input: &CreateCsvImport,
    ) -> Result<Uuid> {
        let (id,): (Uuid,) = sqlx::query_as(
            r"INSERT INTO csv_imports (resource_id, created_by, total_rows, status)
              VALUES ($1, $2, $3, 'pending')
              RETURNING id",
        )
        .bind(input.resource_id)
        .bind(input.created_by)
        .bind(input.total_rows)
        .fetch_one(&mut **tx)
        .await?;
        Ok(id)
    }

    /// Attach the batch id once the queue has accepted it. Separate from
    /// `create_in` so the batch row can be created first.
    pub async fn set_batch_id_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        import_id: Uuid,
        batch_id: Uuid,
    ) -> Result<()> {
        sqlx::query("UPDATE csv_imports SET batch_id = $2 WHERE id = $1")
            .bind(import_id)
            .bind(batch_id)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    pub async fn find(&self, id: Uuid) -> Result<Option<CsvImportRun>> {
        let row = sqlx::query_as::<_, CsvImportRun>(
            r"SELECT id, resource_id, batch_id, created_by, total_rows, status,
                     created_at, finished_at
              FROM csv_imports
              WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Update the run's status (`running`, `succeeded`, `partial`, `failed`,
    /// `cancelled`). When the new status is terminal, stamps `finished_at`.
    pub async fn set_status(&self, id: Uuid, status: CsvImportStatus) -> Result<()> {
        let finished = matches!(
            status,
            CsvImportStatus::Succeeded
                | CsvImportStatus::Partial
                | CsvImportStatus::Failed
                | CsvImportStatus::Cancelled
        );
        sqlx::query(
            r"UPDATE csv_imports
              SET status = $2,
                  finished_at = CASE WHEN $3 THEN now() ELSE finished_at END
              WHERE id = $1",
        )
        .bind(id)
        .bind(status.as_str())
        .bind(finished)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct CsvImportRows {
    pool: PgPool,
}

impl CsvImportRows {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Bulk-insert validated rows in one round trip via UNNEST. Returns the
    /// new row ids in `row_index` order so the caller can chunk them into
    /// per-job `ImportBatchJob` payloads.
    pub async fn create_many_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        import_id: Uuid,
        rows: &[CreateCsvImportRow],
    ) -> Result<Vec<Uuid>> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let indexes: Vec<i32> = rows.iter().map(|r| r.row_index).collect();
        let payloads: Vec<serde_json::Value> = rows.iter().map(|r| r.payload.clone()).collect();

        let ids: Vec<(Uuid,)> = sqlx::query_as(
            r"INSERT INTO csv_import_rows (import_id, row_index, payload)
              SELECT $1, idx, payload
              FROM UNNEST($2::int[], $3::jsonb[]) AS t(idx, payload)
              ORDER BY idx
              RETURNING id",
        )
        .bind(import_id)
        .bind(&indexes)
        .bind(&payloads)
        .fetch_all(&mut **tx)
        .await?;

        Ok(ids.into_iter().map(|(id,)| id).collect())
    }

    pub async fn list(&self, filter: CsvImportRowsFilter) -> Result<Vec<CsvImportRow>> {
        let mut sql = String::from(
            "SELECT id, import_id, row_index, payload, status, error, \
             inserted_record_id, created_at FROM csv_import_rows WHERE 1=1",
        );
        let mut binds: Vec<Bind> = Vec::new();
        if filter.import_id.is_some() {
            binds.push(Bind::Uuid(filter.import_id));
            let _ = write!(sql, " AND import_id = ${}", binds.len());
        }
        if filter.ids.is_some() {
            binds.push(Bind::UuidArray(filter.ids.clone()));
            let _ = write!(sql, " AND id = ANY(${})", binds.len());
        }
        if let Some(status) = filter.status {
            binds.push(Bind::Text(Some(status.as_str().to_owned())));
            let _ = write!(sql, " AND status = ${}", binds.len());
        }
        sql.push_str(" ORDER BY row_index");

        // The query is fully parameterized — every `WHERE` clause uses a
        // bind, and the SQL we splice together only contains parameter
        // placeholders, never any caller-controlled text. `AssertSqlSafe`
        // is the documented escape hatch for this pattern.
        let mut q = sqlx::query_as::<_, CsvImportRow>(AssertSqlSafe(sql));
        for b in binds {
            q = match b {
                Bind::Uuid(v) => q.bind(v),
                Bind::UuidArray(v) => q.bind(v),
                Bind::Text(v) => q.bind(v),
            };
        }
        let rows = q.fetch_all(&self.pool).await?;
        Ok(rows)
    }

    /// Stamp the outcome of one row's insert attempt.
    pub async fn record_outcome(&self, id: Uuid, update: &CsvImportRowUpdate) -> Result<()> {
        sqlx::query(
            r"UPDATE csv_import_rows
              SET status = $2,
                  error = $3,
                  inserted_record_id = $4
              WHERE id = $1",
        )
        .bind(id)
        .bind(update.status.as_str())
        .bind(update.error.as_deref())
        .bind(update.inserted_record_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// `(inserted, failed)` counts for a single import. Used to decide the
    /// final `csv_imports.status` once the batch finishes.
    pub async fn outcome_counts(&self, import_id: Uuid) -> Result<(i64, i64)> {
        let (inserted, failed): (i64, i64) = sqlx::query_as(
            r"SELECT
                COUNT(*) FILTER (WHERE status = 'inserted')::bigint,
                COUNT(*) FILTER (WHERE status = 'failed')::bigint
              FROM csv_import_rows
              WHERE import_id = $1",
        )
        .bind(import_id)
        .fetch_one(&self.pool)
        .await?;
        Ok((inserted, failed))
    }
}

/// Tiny enum so `list`'s dynamic SQL can bind heterogeneous values without
/// pulling in `QueryBuilder` machinery for what is effectively three optional
/// `WHERE` clauses.
enum Bind {
    Uuid(Option<Uuid>),
    UuidArray(Option<Vec<Uuid>>),
    Text(Option<String>),
}
