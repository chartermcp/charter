//! Low-level row access for the background-job queue.
//!
//! High-level dispatch / worker semantics live in the `queue` crate; this
//! module only exposes the four primitive queries (`enqueue`, `claim`,
//! `complete`, `fail`) that the worker loop builds on. The claim query uses
//! `FOR UPDATE SKIP LOCKED` so N workers polling the same queue never collide.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::Result;

pub(crate) mod schema;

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

    /// Enqueue inside an existing transaction. The batch dispatcher uses this
    /// to insert the batch row plus every job in one round trip so a worker
    /// can never observe a batch with fewer rows than `total_jobs`.
    pub async fn enqueue_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        input: EnqueueJob,
    ) -> Result<Uuid> {
        enqueue_one_tx(tx, &input).await
    }

    /// Atomically reserve the next runnable job from any of `queues`.
    ///
    /// `visibility_secs` defines how long the claim remains valid; if the
    /// worker dies before `complete`/`fail`, the row becomes claimable again
    /// once `reserved_until` is in the past — no separate sweeper needed.
    pub async fn claim(
        &self,
        visibility_secs: f64,
        worker_id: &str,
        queues: &[String],
    ) -> Result<Option<ClaimedJob>> {
        let row = sqlx::query_as::<_, ClaimedJob>(
            r"UPDATE queue_jobs
              SET reserved_until = now() + ($1 * interval '1 second'),
                  reserved_by    = $2,
                  attempts       = attempts + 1
              WHERE id = (
                  SELECT id FROM queue_jobs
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
        sqlx::query("DELETE FROM queue_jobs WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Either schedule a retry with `retry_in_secs` of backoff, or move the
    /// row to `queue_failed_jobs` and delete it from `queue_jobs` (when the
    /// worker has decided no more attempts should run). One transaction.
    pub async fn fail(&self, id: Uuid, error: &str, retry_in_secs: Option<f64>) -> Result<()> {
        let mut tx = self.pool.begin().await?;

        if let Some(secs) = retry_in_secs {
            sqlx::query(
                r"UPDATE queue_jobs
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
                r"INSERT INTO queue_failed_jobs (id, queue, job_type, payload, attempts, last_error)
                  SELECT id, queue, job_type, payload, attempts, $2
                  FROM queue_jobs WHERE id = $1",
            )
            .bind(id)
            .bind(error)
            .execute(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM queue_jobs WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Number of rows currently in `queue_jobs`. Used by tests and operator
    /// tooling; not on the worker hot path.
    pub async fn pending_count(&self) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    pub async fn failed_count(&self) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_failed_jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }
}

async fn enqueue_one(pool: &PgPool, input: &EnqueueJob) -> Result<Uuid> {
    let (id,): (Uuid,) = sqlx::query_as(
        r"INSERT INTO queue_jobs (queue, job_type, payload, max_attempts, available_at, batch_id)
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
        r"INSERT INTO queue_jobs (queue, job_type, payload, max_attempts, available_at, batch_id)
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

/// Mirrors Laravel's `job_batches` row. Columns track per-batch lifecycle so a
/// client can poll progress (`pending_jobs == 0` ⇒ done; `failed_jobs > 0`
/// ⇒ partial failure) without scanning `queue_jobs`.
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

    /// Create a batch row inside an existing transaction. `pending_jobs` is
    /// seeded to `total_jobs` so the very first decrement is meaningful.
    pub async fn create_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        input: &CreateBatch,
    ) -> Result<Uuid> {
        let (id,): (Uuid,) = sqlx::query_as(
            r"INSERT INTO queue_job_batches (name, total_jobs, pending_jobs, options)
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
              FROM queue_job_batches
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
            r"UPDATE queue_job_batches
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
    /// job's id to `failed_job_ids`, and stamp `finished_at` if pending hits
    /// zero. Mirrors Laravel: a job only fails the batch after retries are
    /// exhausted — the caller decides when to call this.
    pub async fn record_failure(&self, batch_id: Uuid, job_id: Uuid) -> Result<Option<BatchRow>> {
        let row = sqlx::query_as::<_, BatchRow>(
            r"UPDATE queue_job_batches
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
            r"UPDATE queue_job_batches
              SET cancelled_at = now()
              WHERE id = $1 AND cancelled_at IS NULL",
        )
        .bind(batch_id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// `true` when this batch row has been cancelled. Cheaper than
    /// fetching the whole row when the runner only needs the flag.
    pub async fn is_cancelled(&self, batch_id: Uuid) -> Result<bool> {
        let row: Option<(Option<DateTime<Utc>>,)> =
            sqlx::query_as("SELECT cancelled_at FROM queue_job_batches WHERE id = $1")
                .bind(batch_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.is_some_and(|(c,)| c.is_some()))
    }
}
