//! Postgres- and SQLite-backed background job queue.
//!
//! Jobs are `Serialize + DeserializeOwned` structs implementing [`Job`];
//! workers claim them via dialect-specific locking (`FOR UPDATE SKIP LOCKED`
//! on Postgres, `BEGIN IMMEDIATE` on SQLite) so multiple worker processes
//! pulling from the same queue never collide.
//!
//! ```text
//!   handler ──► Queue::dispatch ──► queue_jobs row
//!                                       │
//!                                       ▼
//!                         Worker (Tokio task per job)
//!                       /                          \
//!                      ▼                            ▼
//!                  Ok(()) → delete           Err → retry w/ backoff
//!                                              └──► queue_failed_jobs
//! ```

pub mod backoff;
mod error;
mod job;
mod queue;
mod registry;
mod worker;

pub use error::{Error, JobError, Result};
pub use job::{Job, JobContext};
pub use queue::{BatchSpec, DispatchedBatch, EnqueueSpec, Queue, QueueExt};
pub use worker::Worker;

mod postgres;
pub use postgres::PostgresQueue;

mod sqlite;
pub use sqlite::SqliteQueue;

use uuid::Uuid;

/// Queue that accepts enqueues without persisting them. Enough for Resource
/// MCP record CRUD, which does not rely on jobs unless import tools are wired.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopQueue;

#[async_trait::async_trait]
impl Queue for NoopQueue {
    async fn enqueue(&self, _spec: EnqueueSpec) -> Result<Uuid> {
        Ok(Uuid::nil())
    }

    async fn enqueue_batch(&self, spec: BatchSpec) -> Result<DispatchedBatch> {
        Ok(DispatchedBatch {
            batch_id: Uuid::nil(),
            job_ids: spec.jobs.iter().map(|_| Uuid::nil()).collect(),
        })
    }
}
