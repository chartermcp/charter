//! Low-level row access for the background-job queue.
//!
//! High-level dispatch / worker semantics live in the `queue` crate; this
//! module only exposes the four primitive queries (`enqueue`, `claim`,
//! `complete`, `fail`) that the worker loop builds on. The claim query uses
//! `FOR UPDATE SKIP LOCKED` so N workers polling the same queue never collide.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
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
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct EnqueueJob {
    pub queue: String,
    pub job_type: String,
    pub payload: serde_json::Value,
    pub max_attempts: i32,
    pub available_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct ClaimedJob {
    pub id: Uuid,
    pub queue: String,
    pub job_type: String,
    pub payload: serde_json::Value,
    pub attempts: i32,
    pub max_attempts: i32,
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
        let (id,): (Uuid,) = sqlx::query_as(
            r"INSERT INTO queue_jobs (queue, job_type, payload, max_attempts, available_at)
              VALUES ($1, $2, $3, $4, $5)
              RETURNING id",
        )
        .bind(&input.queue)
        .bind(&input.job_type)
        .bind(&input.payload)
        .bind(input.max_attempts)
        .bind(input.available_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(id)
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
              RETURNING id, queue, job_type, payload, attempts, max_attempts",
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
