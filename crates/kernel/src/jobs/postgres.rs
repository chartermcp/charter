use crate::db::{Batches, CreateBatch, EnqueueJob, Jobs};
use chrono::Utc;
use sqlx::PgPool;
use uuid::Uuid;

use crate::jobs::error::{Error, Result};
use crate::jobs::queue::{BatchSpec, DispatchedBatch, EnqueueSpec, Queue};

/// Postgres-backed [`Queue`]. Cheap to clone (wraps a [`PgPool`]); typically lives
/// on the HTTP application state so handlers can `state.queue.dispatch(job)`.
#[derive(Debug, Clone)]
pub struct PostgresQueue {
    jobs: Jobs,
    batches: Batches,
    pool: PgPool,
}

impl PostgresQueue {
    pub fn new(pool: PgPool) -> Self {
        Self {
            jobs: Jobs::new(pool.clone()),
            batches: Batches::new(pool.clone()),
            pool,
        }
    }

    /// Underlying [`Jobs`] handle. Exposed for tests and operator tooling.
    pub const fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Underlying [`Batches`] handle. Exposed so handlers can poll batch status
    /// without needing a separate pool clone.
    pub const fn batches(&self) -> &Batches {
        &self.batches
    }

    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }
}

/// Translate a backend-agnostic [`EnqueueSpec`] into the `db` row input,
/// resolving the relative `delay` against the current time.
pub(crate) fn to_db_job(spec: EnqueueSpec, batch_id: Option<Uuid>) -> EnqueueJob {
    let available_at = Utc::now()
        + chrono::Duration::from_std(spec.delay).unwrap_or_else(|_| chrono::Duration::zero());
    EnqueueJob {
        queue: spec.queue,
        job_type: spec.job_type,
        payload: spec.payload,
        max_attempts: spec.max_attempts,
        available_at,
        batch_id,
    }
}

#[async_trait::async_trait]
impl Queue for PostgresQueue {
    async fn enqueue(&self, spec: EnqueueSpec) -> Result<Uuid> {
        let queue = spec.queue.clone();
        let job_type = spec.job_type.clone();
        let id = self.jobs.enqueue(to_db_job(spec, None)).await?;
        tracing::debug!(%job_type, %id, %queue, "queue.dispatch");
        Ok(id)
    }

    /// Creates a `queue_job_batches` row first, then enqueues every job with its
    /// `batch_id` set, all inside one transaction so a worker can never see a
    /// batch with `pending_jobs < jobs_enqueued`.
    async fn enqueue_batch(&self, spec: BatchSpec) -> Result<DispatchedBatch> {
        let BatchSpec {
            name,
            options,
            jobs,
        } = spec;
        let total_jobs = i32::try_from(jobs.len()).map_err(|_| Error::BatchTooLarge(jobs.len()))?;
        if total_jobs == 0 {
            return Err(Error::EmptyBatch);
        }

        let mut tx = self.pool.begin().await?;

        let batch_id = self
            .batches
            .create_in(
                &mut tx,
                &CreateBatch {
                    name: name.clone(),
                    total_jobs,
                    options,
                },
            )
            .await?;

        let inputs: Vec<EnqueueJob> = jobs
            .into_iter()
            .map(|job| to_db_job(job, Some(batch_id)))
            .collect();
        let job_ids = self.jobs.enqueue_many_in(&mut tx, &inputs).await?;

        tx.commit().await?;

        tracing::debug!(name = %name, %batch_id, total_jobs, "queue.dispatch_batch");

        Ok(DispatchedBatch { batch_id, job_ids })
    }
}
