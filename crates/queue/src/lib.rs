//! Postgres-backed background job queue.
//!
//! Inspired by Laravel's `Queue::dispatch(Job)` API but Rust-native. Jobs are
//! `Serialize + DeserializeOwned` structs implementing [`Job`]; workers claim
//! them via `SELECT … FOR UPDATE SKIP LOCKED` so multiple worker processes
//! pulling from the same queue never collide.
//!
//! # Lifecycle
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
//!
//! # Example
//!
//! ```ignore
//! #[derive(serde::Serialize, serde::Deserialize)]
//! struct SendEmail { to: String, subject: String }
//!
//! #[async_trait::async_trait]
//! impl queue::Job for SendEmail {
//!     const JOB_TYPE: &'static str = "send_email";
//!     async fn handle(self, _ctx: queue::JobContext) -> Result<(), queue::JobError> {
//!         // ...send the email...
//!         Ok(())
//!     }
//! }
//!
//! // Dispatch:
//! state.queue.dispatch(SendEmail { to, subject }).await?;
//!
//! // Worker:
//! queue::Worker::new(pool)
//!     .register::<SendEmail>()
//!     .concurrency(8)
//!     .run(tokio::signal::ctrl_c().map(|_| ()))
//!     .await?;
//! ```

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

pub mod backoff;
mod error;
mod job;
mod queue;
mod registry;
mod worker;

pub use error::{Error, JobError, Result};
pub use job::{Job, JobContext};
pub use queue::DatabaseQueue;
use serde_json::Value;
use uuid::Uuid;
pub use worker::Worker;

/// Outcome of `Queue::dispatch_batch`. Holds the new batch id and every job
/// id that was enqueued, in dispatch order.
#[derive(Debug, Clone)]
pub struct DispatchedBatch {
    pub batch_id: Uuid,
    pub job_ids: Vec<Uuid>,
}

#[async_trait::async_trait]
pub trait Queue: Send + Sync {
    /// Dispatches a job to the queue.
    async fn dispatch<J: Job>(&self, job: J) -> Result<Uuid>;

    /// Dispatches a job to the queue if the condition is true.
    async fn dispatch_if<J: Job>(&self, condition: bool, job: J) -> Result<Uuid>;

    /// Dispatches a job to the queue after a delay (using a time duration).
    async fn dispatch_after<J: Job>(&self, delay: std::time::Duration, job: J) -> Result<Uuid>;

    /// Dispatches a batch of jobs to the queue.
    async fn dispatch_batch<J, I>(
        &self,
        name: &str,
        jobs: I,
        options: Value,
    ) -> Result<DispatchedBatch>;
}
