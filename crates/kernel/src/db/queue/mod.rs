//! Low-level row access for the background-job queue.
//!
//! High-level dispatch / worker semantics live in the `queue` crate; this
//! module exposes the primitive queries (`enqueue`, `claim`, `complete`,
//! `fail`) the worker loop builds on. Postgres `claim` uses
//! `FOR UPDATE SKIP LOCKED`; SQLite uses `BEGIN IMMEDIATE` (see [`sqlite`]).

#![allow(clippy::same_name_method)] // JobStore/BatchesStore mirror inherent Postgres APIs
#![allow(clippy::use_self)] // inherent UFCS from trait impls must name the type

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::db::Result;

mod sqlite;
pub use sqlite::{SqliteBatches, SqliteJobs};

/// Worker-facing job claim / complete / fail surface, shared by Postgres and
/// SQLite backends so the `queue` crate worker can stay dialect-agnostic.
#[async_trait::async_trait]
pub trait JobStore: Send + Sync {
    /// Atomically reserve the next runnable job from any of `queues`.
    async fn claim(
        &self,
        visibility_secs: f64,
        worker_id: &str,
        queues: &[String],
    ) -> Result<Option<ClaimedJob>>;

    /// Delete a successfully handled job.
    async fn complete(&self, id: Uuid) -> Result<()>;

    /// Retry after `retry_in_secs`, or move to `queue_failed_jobs` when `None`.
    async fn fail(&self, id: Uuid, error: &str, retry_in_secs: Option<f64>) -> Result<()>;
}

/// Worker-facing batch counter / cancellation surface.
#[async_trait::async_trait]
pub trait BatchesStore: Send + Sync {
    /// Decrement `pending_jobs`; stamp `finished_at` when it hits zero.
    async fn record_success(&self, batch_id: Uuid) -> Result<Option<BatchRow>>;

    /// Record a terminal job failure against the batch.
    async fn record_failure(&self, batch_id: Uuid, job_id: Uuid) -> Result<Option<BatchRow>>;

    /// Whether this batch has been cancelled.
    async fn is_cancelled(&self, batch_id: Uuid) -> Result<bool>;
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct JobRow {
    pub id: Uuid,
    pub queue: String,
    pub job_type: String,
    pub payload: serde_json::Value,
    pub attempts: i32,
    pub max_attempts: i32,
    pub available_at: DateTime<Utc>,
    pub reserved_until: Option<DateTime<Utc>>,
    pub reserved_by: Option<String>,
    pub last_error: Option<String>,
    pub batch_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct EnqueueJob {
    pub queue: String,
    pub job_type: String,
    pub payload: serde_json::Value,
    pub max_attempts: i32,
    pub available_at: DateTime<Utc>,
    pub batch_id: Option<Uuid>,
}

#[derive(Debug, Clone, FromRow)]
pub struct ClaimedJob {
    pub id: Uuid,
    pub queue: String,
    pub job_type: String,
    pub payload: serde_json::Value,
    pub attempts: i32,
    pub max_attempts: i32,
    pub batch_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct Jobs {
    pool: PgPool,
}

impl Jobs {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn enqueue(&self, input: EnqueueJob) -> Result<Uuid> {
        let id = enqueue_one(&self.pool, &input).await?;
        Ok(id)
    }

    /// Enqueue inside an existing transaction, so a worker can never observe
    /// a batch with fewer rows than `total_jobs`.
    pub async fn enqueue_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        input: EnqueueJob,
    ) -> Result<Uuid> {
        enqueue_one_tx(tx, &input).await
    }

    /// Enqueue many jobs in one round trip, inside an existing transaction.
    /// The jobs are packed into a single jsonb array and exploded server-side
    /// with `WITH ORDINALITY`, so the `ORDER BY ord` on the insert's source
    /// keeps the returned ids in the same order as `inputs`.
    pub async fn enqueue_many_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        inputs: &[EnqueueJob],
    ) -> Result<Vec<Uuid>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }

        let elems: Vec<serde_json::Value> = inputs
            .iter()
            .map(|input| {
                serde_json::json!({
                    "queue": input.queue,
                    "job_type": input.job_type,
                    "payload": input.payload,
                    "max_attempts": input.max_attempts,
                    "available_at": input.available_at,
                    "batch_id": input.batch_id,
                })
            })
            .collect();

        let rows: Vec<(Uuid,)> = sqlx::query_as(
            r"INSERT INTO metadata_queue_jobs (queue, job_type, payload, max_attempts, available_at, batch_id)
              SELECT j->>'queue',
                     j->>'job_type',
                     j->'payload',
                     (j->>'max_attempts')::int,
                     (j->>'available_at')::timestamptz,
                     (j->>'batch_id')::uuid
              FROM jsonb_array_elements($1::jsonb) WITH ORDINALITY AS t(j, ord)
              ORDER BY ord
              RETURNING id",
        )
        .bind(serde_json::Value::Array(elems))
        .fetch_all(&mut **tx)
        .await?;

        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    /// Atomically reserve the next runnable job from any of `queues`. If the
    /// worker dies before `complete`/`fail`, the row becomes claimable again
    /// once `reserved_until` (bounded by `visibility_secs`) is past.
    pub async fn claim(
        &self,
        visibility_secs: f64,
        worker_id: &str,
        queues: &[String],
    ) -> Result<Option<ClaimedJob>> {
        let row = sqlx::query_as::<_, ClaimedJob>(
            r"UPDATE metadata_queue_jobs
              SET reserved_until = now() + ($1 * interval '1 second'),
                  reserved_by    = $2,
                  attempts       = attempts + 1
              WHERE id = (
                  SELECT id FROM metadata_queue_jobs
                  WHERE queue = ANY($3)
                    AND available_at <= now()
                    AND (reserved_until IS NULL OR reserved_until < now())
                  ORDER BY available_at
                  FOR UPDATE SKIP LOCKED
                  LIMIT 1
              )
              RETURNING id, queue, job_type, payload, attempts, max_attempts, batch_id",
        )
        .bind(visibility_secs)
        .bind(worker_id)
        .bind(queues)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn complete(&self, id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM metadata_queue_jobs WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Either schedule a retry after `retry_in_secs`, or move the row to
    /// `queue_failed_jobs` and delete it from `queue_jobs`. One transaction.
    pub async fn fail(&self, id: Uuid, error: &str, retry_in_secs: Option<f64>) -> Result<()> {
        let mut tx = self.pool.begin().await?;

        if let Some(secs) = retry_in_secs {
            sqlx::query(
                r"UPDATE metadata_queue_jobs
                  SET reserved_until = NULL,
                      reserved_by    = NULL,
                      available_at   = now() + ($2 * interval '1 second'),
                      last_error     = $3
                  WHERE id = $1",
            )
            .bind(id)
            .bind(secs)
            .bind(error)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                r"INSERT INTO metadata_queue_failed_jobs (id, queue, job_type, payload, attempts, last_error)
                  SELECT id, queue, job_type, payload, attempts, $2
                  FROM metadata_queue_jobs WHERE id = $1",
            )
            .bind(id)
            .bind(error)
            .execute(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM metadata_queue_jobs WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Number of rows currently in `queue_jobs`. Not on the worker hot path.
    pub async fn pending_count(&self) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_queue_jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    pub async fn failed_count(&self) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_queue_failed_jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }
}

#[async_trait::async_trait]
impl JobStore for Jobs {
    async fn claim(
        &self,
        visibility_secs: f64,
        worker_id: &str,
        queues: &[String],
    ) -> Result<Option<ClaimedJob>> {
        Jobs::claim(self, visibility_secs, worker_id, queues).await
    }

    async fn complete(&self, id: Uuid) -> Result<()> {
        Jobs::complete(self, id).await
    }

    async fn fail(&self, id: Uuid, error: &str, retry_in_secs: Option<f64>) -> Result<()> {
        Jobs::fail(self, id, error, retry_in_secs).await
    }
}

async fn enqueue_one(pool: &PgPool, input: &EnqueueJob) -> Result<Uuid> {
    let (id,): (Uuid,) = sqlx::query_as(
        r"INSERT INTO metadata_queue_jobs (queue, job_type, payload, max_attempts, available_at, batch_id)
          VALUES ($1, $2, $3, $4, $5, $6)
          RETURNING id",
    )
    .bind(&input.queue)
    .bind(&input.job_type)
    .bind(&input.payload)
    .bind(input.max_attempts)
    .bind(input.available_at)
    .bind(input.batch_id)
    .fetch_one(pool)
    .await?;
    Ok(id)
}

async fn enqueue_one_tx(tx: &mut Transaction<'_, Postgres>, input: &EnqueueJob) -> Result<Uuid> {
    let (id,): (Uuid,) = sqlx::query_as(
        r"INSERT INTO metadata_queue_jobs (queue, job_type, payload, max_attempts, available_at, batch_id)
          VALUES ($1, $2, $3, $4, $5, $6)
          RETURNING id",
    )
    .bind(&input.queue)
    .bind(&input.job_type)
    .bind(&input.payload)
    .bind(input.max_attempts)
    .bind(input.available_at)
    .bind(input.batch_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

/// Mirrors Laravel's `job_batches` row. Tracks per-batch lifecycle so a client
/// can poll progress without scanning `queue_jobs`.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct BatchRow {
    pub id: Uuid,
    pub name: String,
    pub total_jobs: i32,
    pub pending_jobs: i32,
    pub failed_jobs: i32,
    pub failed_job_ids: serde_json::Value,
    pub options: serde_json::Value,
    pub cancelled_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Inputs to create a new batch row before enqueuing its jobs.
#[derive(Debug, Clone)]
pub struct CreateBatch {
    pub name: String,
    pub total_jobs: i32,
    pub options: serde_json::Value,
}

/// Query helper for `queue_job_batches`. Cheap to clone (wraps a `PgPool`).
#[derive(Debug, Clone)]
pub struct Batches {
    pool: PgPool,
}

impl Batches {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Create a batch row inside an existing transaction, seeding
    /// `pending_jobs` to `total_jobs`.
    pub async fn create_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        input: &CreateBatch,
    ) -> Result<Uuid> {
        let (id,): (Uuid,) = sqlx::query_as(
            r"INSERT INTO metadata_queue_job_batches (name, total_jobs, pending_jobs, options)
              VALUES ($1, $2, $2, $3)
              RETURNING id",
        )
        .bind(&input.name)
        .bind(input.total_jobs)
        .bind(&input.options)
        .fetch_one(&mut **tx)
        .await?;
        Ok(id)
    }

    pub async fn find(&self, id: Uuid) -> Result<Option<BatchRow>> {
        let row = sqlx::query_as::<_, BatchRow>(
            r"SELECT id, name, total_jobs, pending_jobs, failed_jobs, failed_job_ids,
                     options, cancelled_at, created_at, finished_at
              FROM metadata_queue_job_batches
              WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Decrement `pending_jobs`; if it hits zero, stamp `finished_at`.
    pub async fn record_success(&self, batch_id: Uuid) -> Result<Option<BatchRow>> {
        let row = sqlx::query_as::<_, BatchRow>(
            r"UPDATE metadata_queue_job_batches
              SET pending_jobs = pending_jobs - 1,
                  finished_at  = CASE
                      WHEN pending_jobs - 1 = 0 THEN now()
                      ELSE finished_at
                  END
              WHERE id = $1
              RETURNING id, name, total_jobs, pending_jobs, failed_jobs, failed_job_ids,
                        options, cancelled_at, created_at, finished_at",
        )
        .bind(batch_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Decrement `pending_jobs`, increment `failed_jobs`, append the failing
    /// job's id, and stamp `finished_at` if pending hits zero. Caller decides
    /// when a job has exhausted retries and should count as a batch failure.
    pub async fn record_failure(&self, batch_id: Uuid, job_id: Uuid) -> Result<Option<BatchRow>> {
        let row = sqlx::query_as::<_, BatchRow>(
            r"UPDATE metadata_queue_job_batches
              SET pending_jobs   = pending_jobs - 1,
                  failed_jobs    = failed_jobs + 1,
                  failed_job_ids = failed_job_ids || to_jsonb($2::uuid),
                  finished_at    = CASE
                      WHEN pending_jobs - 1 = 0 THEN now()
                      ELSE finished_at
                  END
              WHERE id = $1
              RETURNING id, name, total_jobs, pending_jobs, failed_jobs, failed_job_ids,
                        options, cancelled_at, created_at, finished_at",
        )
        .bind(batch_id)
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Mark the batch cancelled. The worker checks this at claim time and
    /// drops any remaining jobs as no-ops.
    pub async fn cancel(&self, batch_id: Uuid) -> Result<bool> {
        let result = sqlx::query(
            r"UPDATE metadata_queue_job_batches
              SET cancelled_at = now()
              WHERE id = $1 AND cancelled_at IS NULL",
        )
        .bind(batch_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// `true` when this batch row has been cancelled; cheaper than fetching
    /// the whole row.
    pub async fn is_cancelled(&self, batch_id: Uuid) -> Result<bool> {
        let row: Option<(Option<DateTime<Utc>>,)> =
            sqlx::query_as("SELECT cancelled_at FROM metadata_queue_job_batches WHERE id = $1")
                .bind(batch_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.is_some_and(|(c,)| c.is_some()))
    }
}

#[async_trait::async_trait]
impl BatchesStore for Batches {
    async fn record_success(&self, batch_id: Uuid) -> Result<Option<BatchRow>> {
        Batches::record_success(self, batch_id).await
    }

    async fn record_failure(&self, batch_id: Uuid, job_id: Uuid) -> Result<Option<BatchRow>> {
        Batches::record_failure(self, batch_id, job_id).await
    }

    async fn is_cancelled(&self, batch_id: Uuid) -> Result<bool> {
        Batches::is_cancelled(self, batch_id).await
    }
}
