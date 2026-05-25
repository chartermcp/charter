use std::time::Duration;

use chrono::Utc;
use db::{EnqueueJob, Jobs, Pool};
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::job::Job;

/// Dispatcher handle. Cheap to clone (wraps a [`Pool`]); typically lives on
/// the HTTP application state so handlers can `state.queue.dispatch(job)`.
#[derive(Debug, Clone)]
pub struct Queue {
    jobs: Jobs,
}

impl Queue {
    pub const fn new(pool: Pool) -> Self {
        Self {
            jobs: Jobs::new(pool),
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
            })
            .await?;

        tracing::debug!(job_type = J::JOB_TYPE, %id, queue, "queue.dispatch");
        Ok(id)
    }

    /// Underlying [`Jobs`] handle. Exposed for tests and operator tooling.
    pub const fn jobs(&self) -> &Jobs {
        &self.jobs
    }
}
