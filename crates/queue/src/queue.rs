use std::time::Duration;

use chrono::Utc;
use db::{Batches, CreateBatch, EnqueueJob, Jobs, Pool};
use serde_json::Value;
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::job::Job;

/// Dispatcher handle. Cheap to clone (wraps a [`Pool`]); typically lives on
/// the HTTP application state so handlers can `state.queue.dispatch(job)`.
#[derive(Debug, Clone)]
pub struct DatabaseQueue {
    jobs: Jobs,
    batches: Batches,
    pool: Pool,
}

/// Outcome of `Queue::dispatch_batch`. Holds the new batch id and every job
/// id that was enqueued, in dispatch order.
#[derive(Debug, Clone)]
pub struct DispatchedBatch {
    pub batch_id: Uuid,
    pub job_ids: Vec<Uuid>,
}

impl DatabaseQueue {
    pub fn new(pool: Pool) -> Self {
        Self {
            jobs: Jobs::new(pool.clone()),
            batches: Batches::new(pool.clone()),
            pool,
        }
    }

    /// Run as soon as a worker is free.
    pub async fn dispatch<J: Job>(&self, job: J) -> Result<Uuid> {
        self.enqueue::<J>(J::QUEUE, &job, Duration::ZERO).await
    }

    /// Run on a specific queue name (overrides `J::QUEUE`).
    pub async fn dispatch_on<J: Job>(&self, queue: &str, job: J) -> Result<Uuid> {
        self.enqueue::<J>(queue, &job, Duration::ZERO).await
    }

    /// Delay before the job becomes claimable.
    pub async fn dispatch_after<J: Job>(&self, job: J, delay: Duration) -> Result<Uuid> {
        self.enqueue::<J>(J::QUEUE, &job, delay).await
    }

    async fn enqueue<J: Job>(&self, queue: &str, job: &J, delay: Duration) -> Result<Uuid> {
        let payload = serde_json::to_value(job).map_err(Error::Serialize)?;
        let available_at = Utc::now()
            + chrono::Duration::from_std(delay).unwrap_or_else(|_| chrono::Duration::zero());

        let id = self
            .jobs
            .enqueue(EnqueueJob {
                queue: queue.to_owned(),
                job_type: J::JOB_TYPE.to_owned(),
                payload,
                max_attempts: J::MAX_ATTEMPTS,
                available_at,
                batch_id: None,
            })
            .await?;

        tracing::debug!(job_type = J::JOB_TYPE, %id, queue, "queue.dispatch");
        Ok(id)
    }

    /// Dispatch every job in `jobs` as part of one Laravel-style batch.
    /// Creates a `queue_job_batches` row first, then enqueues every job with
    /// its `batch_id` set, all inside a single transaction so a worker can
    /// never see a batch with `pending_jobs < jobs_enqueued`.
    pub async fn dispatch_batch<J, I>(
        &self,
        name: &str,
        jobs: I,
        options: Value,
    ) -> Result<DispatchedBatch>
    where
        J: Job,
        I: IntoIterator<Item = J>,
    {
        let jobs: Vec<J> = jobs.into_iter().collect();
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
                    name: name.to_owned(),
                    total_jobs,
                    options,
                },
            )
            .await?;

        let available_at = Utc::now();
        let mut job_ids = Vec::with_capacity(jobs.len());

        for job in &jobs {
            let payload = serde_json::to_value(job).map_err(Error::Serialize)?;
            let id = self
                .jobs
                .enqueue_in(
                    &mut tx,
                    EnqueueJob {
                        queue: J::QUEUE.to_owned(),
                        job_type: J::JOB_TYPE.to_owned(),
                        payload,
                        max_attempts: J::MAX_ATTEMPTS,
                        available_at,
                        batch_id: Some(batch_id),
                    },
                )
                .await?;
            job_ids.push(id);
        }

        tx.commit().await?;

        tracing::debug!(
            job_type = J::JOB_TYPE,
            %batch_id,
            total_jobs,
            "queue.dispatch_batch"
        );

        Ok(DispatchedBatch { batch_id, job_ids })
    }

    /// Underlying [`Jobs`] handle. Exposed for tests and operator tooling.
    pub const fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Underlying [`Batches`] handle. Exposed so handlers can poll batch
    /// status without needing a separate pool clone.
    pub const fn batches(&self) -> &Batches {
        &self.batches
    }

    pub const fn pool(&self) -> &Pool {
        &self.pool
    }
}
