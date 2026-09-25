use crate::db::{CreateBatch, EnqueueJob, SqliteBatches, SqliteJobs};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::jobs::error::{Error, Result};
use crate::jobs::postgres::to_db_job;
use crate::jobs::queue::{BatchSpec, DispatchedBatch, EnqueueSpec, Queue};

/// SQLite-backed [`Queue`]. Cheap to clone (wraps a [`SqlitePool`]).
///
/// Concurrent workers serialize claims via `BEGIN IMMEDIATE` rather than
/// `FOR UPDATE SKIP LOCKED` (see `crate::db::queue::SqliteJobs`).
#[derive(Debug, Clone)]
pub struct SqliteQueue {
    jobs: SqliteJobs,
    batches: SqliteBatches,
    pool: SqlitePool,
}

impl SqliteQueue {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            jobs: SqliteJobs::new(pool.clone()),
            batches: SqliteBatches::new(pool.clone()),
            pool,
        }
    }

    pub const fn jobs(&self) -> &SqliteJobs {
        &self.jobs
    }

    pub const fn batches(&self) -> &SqliteBatches {
        &self.batches
    }

    pub const fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

#[async_trait::async_trait]
impl Queue for SqliteQueue {
    async fn enqueue(&self, spec: EnqueueSpec) -> Result<Uuid> {
        let queue = spec.queue.clone();
        let job_type = spec.job_type.clone();
        let id = self.jobs.enqueue(to_db_job(spec, None)).await?;
        tracing::debug!(%job_type, %id, %queue, "queue.dispatch");
        Ok(id)
    }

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
