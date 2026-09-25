//! SQLite-backed queue row access.
//!
//! Claim uses `BEGIN IMMEDIATE` so concurrent workers serialize on the write
//! lock instead of `FOR UPDATE SKIP LOCKED` (Postgres-only).

use chrono::{DateTime, Utc};
use sqlx::{QueryBuilder, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use super::{BatchRow, BatchesStore, ClaimedJob, CreateBatch, EnqueueJob, JobStore};
use crate::db::Result as DbResult;

/// SQLite [`JobStore`]. Cheap to clone (wraps a [`SqlitePool`]).
#[derive(Debug, Clone)]
pub struct SqliteJobs {
    pool: SqlitePool,
}

impl SqliteJobs {
    pub const fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn enqueue(&self, input: EnqueueJob) -> DbResult<Uuid> {
        enqueue_one(&self.pool, &input).await
    }

    /// Enqueue inside an existing transaction.
    pub async fn enqueue_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        input: EnqueueJob,
    ) -> DbResult<Uuid> {
        enqueue_one_tx(tx, &input).await
    }

    /// Insert each job in order inside `tx` (no `jsonb_array_elements`).
    pub async fn enqueue_many_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        inputs: &[EnqueueJob],
    ) -> DbResult<Vec<Uuid>> {
        let mut ids = Vec::with_capacity(inputs.len());
        for input in inputs {
            ids.push(enqueue_one_tx(tx, input).await?);
        }
        Ok(ids)
    }

    pub async fn pending_count(&self) -> DbResult<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_queue_jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    pub async fn failed_count(&self) -> DbResult<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_queue_failed_jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }
}

#[async_trait::async_trait]
impl JobStore for SqliteJobs {
    async fn claim(
        &self,
        visibility_secs: f64,
        worker_id: &str,
        queues: &[String],
    ) -> DbResult<Option<ClaimedJob>> {
        if queues.is_empty() {
            return Ok(None);
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let now = Utc::now();
        let reserved_until = add_secs(now, visibility_secs);

        let id = {
            let mut qb: QueryBuilder<Sqlite> =
                QueryBuilder::new("SELECT id FROM metadata_queue_jobs WHERE queue IN (");
            {
                let mut separated = qb.separated(", ");
                for q in queues {
                    separated.push_bind(q.as_str());
                }
            }
            qb.push(") AND available_at <= ");
            qb.push_bind(now.to_rfc3339());
            qb.push(" AND (reserved_until IS NULL OR reserved_until < ");
            qb.push_bind(now.to_rfc3339());
            qb.push(") ORDER BY available_at LIMIT 1");

            let row: Option<(String,)> = qb.build_query_as().fetch_optional(&mut *tx).await?;
            let Some((id,)) = row else {
                tx.commit().await?;
                return Ok(None);
            };
            parse_uuid(&id)?
        };

        let row = sqlx::query_as::<_, ClaimedJobRow>(
            r"UPDATE metadata_queue_jobs
              SET reserved_until = $1,
                  reserved_by    = $2,
                  attempts       = attempts + 1
              WHERE id = $3
              RETURNING id, queue, job_type, payload, attempts, max_attempts, batch_id",
        )
        .bind(reserved_until.to_rfc3339())
        .bind(worker_id)
        .bind(id.to_string())
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(Some(row.into_claimed()?))
    }

    async fn complete(&self, id: Uuid) -> DbResult<()> {
        sqlx::query("DELETE FROM metadata_queue_jobs WHERE id = $1")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn fail(&self, id: Uuid, error: &str, retry_in_secs: Option<f64>) -> DbResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

        if let Some(secs) = retry_in_secs {
            let available_at = add_secs(Utc::now(), secs);
            sqlx::query(
                r"UPDATE metadata_queue_jobs
                  SET reserved_until = NULL,
                      reserved_by    = NULL,
                      available_at   = $2,
                      last_error     = $3
                  WHERE id = $1",
            )
            .bind(id.to_string())
            .bind(available_at.to_rfc3339())
            .bind(error)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                r"INSERT INTO metadata_queue_failed_jobs (id, queue, job_type, payload, attempts, last_error)
                  SELECT id, queue, job_type, payload, attempts, $2
                  FROM metadata_queue_jobs WHERE id = $1",
            )
            .bind(id.to_string())
            .bind(error)
            .execute(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM metadata_queue_jobs WHERE id = $1")
                .bind(id.to_string())
                .execute(&mut *tx)
                .await?;
        }

        tx.commit().await?;
        Ok(())
    }
}

/// SQLite [`BatchesStore`].
#[derive(Debug, Clone)]
pub struct SqliteBatches {
    pool: SqlitePool,
}

impl SqliteBatches {
    pub const fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Create a batch row inside an existing transaction.
    pub async fn create_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        input: &CreateBatch,
    ) -> DbResult<Uuid> {
        let id = Uuid::new_v4();
        sqlx::query(
            r"INSERT INTO metadata_queue_job_batches (id, name, total_jobs, pending_jobs, options)
              VALUES ($1, $2, $3, $3, $4)",
        )
        .bind(id.to_string())
        .bind(&input.name)
        .bind(input.total_jobs)
        .bind(input.options.to_string())
        .execute(&mut **tx)
        .await?;
        Ok(id)
    }

    pub async fn find(&self, id: Uuid) -> DbResult<Option<BatchRow>> {
        let row = sqlx::query_as::<_, BatchRowSqlite>(
            r"SELECT id, name, total_jobs, pending_jobs, failed_jobs, failed_job_ids,
                     options, cancelled_at, created_at, finished_at
              FROM metadata_queue_job_batches
              WHERE id = $1",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(BatchRowSqlite::into_batch).transpose()
    }

    pub async fn cancel(&self, batch_id: Uuid) -> DbResult<bool> {
        let now = Utc::now().to_rfc3339();
        let result = sqlx::query(
            r"UPDATE metadata_queue_job_batches
              SET cancelled_at = $2
              WHERE id = $1 AND cancelled_at IS NULL",
        )
        .bind(batch_id.to_string())
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[async_trait::async_trait]
impl BatchesStore for SqliteBatches {
    async fn record_success(&self, batch_id: Uuid) -> DbResult<Option<BatchRow>> {
        let now = Utc::now().to_rfc3339();
        let row = sqlx::query_as::<_, BatchRowSqlite>(
            r"UPDATE metadata_queue_job_batches
              SET pending_jobs = pending_jobs - 1,
                  finished_at  = CASE
                      WHEN pending_jobs - 1 = 0 THEN $2
                      ELSE finished_at
                  END
              WHERE id = $1
              RETURNING id, name, total_jobs, pending_jobs, failed_jobs, failed_job_ids,
                        options, cancelled_at, created_at, finished_at",
        )
        .bind(batch_id.to_string())
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        row.map(BatchRowSqlite::into_batch).transpose()
    }

    async fn record_failure(&self, batch_id: Uuid, job_id: Uuid) -> DbResult<Option<BatchRow>> {
        let now = Utc::now().to_rfc3339();
        let row = sqlx::query_as::<_, BatchRowSqlite>(
            r"UPDATE metadata_queue_job_batches
              SET pending_jobs   = pending_jobs - 1,
                  failed_jobs    = failed_jobs + 1,
                  failed_job_ids = json_insert(COALESCE(failed_job_ids, '[]'), '$[#]', $2),
                  finished_at    = CASE
                      WHEN pending_jobs - 1 = 0 THEN $3
                      ELSE finished_at
                  END
              WHERE id = $1
              RETURNING id, name, total_jobs, pending_jobs, failed_jobs, failed_job_ids,
                        options, cancelled_at, created_at, finished_at",
        )
        .bind(batch_id.to_string())
        .bind(job_id.to_string())
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        row.map(BatchRowSqlite::into_batch).transpose()
    }

    async fn is_cancelled(&self, batch_id: Uuid) -> DbResult<bool> {
        let row: Option<(Option<String>,)> =
            sqlx::query_as("SELECT cancelled_at FROM metadata_queue_job_batches WHERE id = $1")
                .bind(batch_id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.is_some_and(|(c,)| c.is_some()))
    }
}

async fn enqueue_one(pool: &SqlitePool, input: &EnqueueJob) -> DbResult<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        r"INSERT INTO metadata_queue_jobs (id, queue, job_type, payload, max_attempts, available_at, batch_id)
          VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id.to_string())
    .bind(&input.queue)
    .bind(&input.job_type)
    .bind(input.payload.to_string())
    .bind(input.max_attempts)
    .bind(input.available_at.to_rfc3339())
    .bind(input.batch_id.map(|b| b.to_string()))
    .execute(pool)
    .await?;
    Ok(id)
}

async fn enqueue_one_tx(tx: &mut Transaction<'_, Sqlite>, input: &EnqueueJob) -> DbResult<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        r"INSERT INTO metadata_queue_jobs (id, queue, job_type, payload, max_attempts, available_at, batch_id)
          VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id.to_string())
    .bind(&input.queue)
    .bind(&input.job_type)
    .bind(input.payload.to_string())
    .bind(input.max_attempts)
    .bind(input.available_at.to_rfc3339())
    .bind(input.batch_id.map(|b| b.to_string()))
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

fn add_secs(now: DateTime<Utc>, secs: f64) -> DateTime<Utc> {
    if !secs.is_finite() || secs <= 0.0 {
        return now;
    }
    // Cap at ~24 days of millis so the i64 cast cannot overflow Duration.
    let millis = (secs * 1000.0).min(2_000_000_000.0);
    #[allow(clippy::cast_possible_truncation)] // capped above
    let millis_i64 = millis as i64;
    now + chrono::Duration::milliseconds(millis_i64)
}

fn parse_uuid(s: &str) -> DbResult<Uuid> {
    Uuid::parse_str(s).map_err(|err| {
        crate::db::Error::Internal(format!("invalid uuid `{s}` in queue table: {err}"))
    })
}

fn parse_dt(s: &str) -> DbResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|_| {
            // strftime defaults sometimes omit the offset; treat as UTC.
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.fZ")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f"))
                .map(|naive| naive.and_utc())
        })
        .map_err(|err| {
            crate::db::Error::Internal(format!("invalid timestamp `{s}` in queue table: {err}"))
        })
}

#[derive(Debug, sqlx::FromRow)]
struct ClaimedJobRow {
    id: String,
    queue: String,
    job_type: String,
    payload: String,
    attempts: i32,
    max_attempts: i32,
    batch_id: Option<String>,
}

impl ClaimedJobRow {
    fn into_claimed(self) -> DbResult<ClaimedJob> {
        let payload = serde_json::from_str(&self.payload).map_err(|err| {
            crate::db::Error::Internal(format!("invalid job payload JSON: {err}"))
        })?;
        Ok(ClaimedJob {
            id: parse_uuid(&self.id)?,
            queue: self.queue,
            job_type: self.job_type,
            payload,
            attempts: self.attempts,
            max_attempts: self.max_attempts,
            batch_id: self.batch_id.as_deref().map(parse_uuid).transpose()?,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct BatchRowSqlite {
    id: String,
    name: String,
    total_jobs: i32,
    pending_jobs: i32,
    failed_jobs: i32,
    failed_job_ids: String,
    options: String,
    cancelled_at: Option<String>,
    created_at: String,
    finished_at: Option<String>,
}

impl BatchRowSqlite {
    fn into_batch(self) -> DbResult<BatchRow> {
        Ok(BatchRow {
            id: parse_uuid(&self.id)?,
            name: self.name,
            total_jobs: self.total_jobs,
            pending_jobs: self.pending_jobs,
            failed_jobs: self.failed_jobs,
            failed_job_ids: serde_json::from_str(&self.failed_job_ids).map_err(|err| {
                crate::db::Error::Internal(format!("invalid failed_job_ids JSON: {err}"))
            })?,
            options: serde_json::from_str(&self.options).map_err(|err| {
                crate::db::Error::Internal(format!("invalid batch options JSON: {err}"))
            })?,
            cancelled_at: self.cancelled_at.as_deref().map(parse_dt).transpose()?,
            created_at: parse_dt(&self.created_at)?,
            finished_at: self.finished_at.as_deref().map(parse_dt).transpose()?,
        })
    }
}
