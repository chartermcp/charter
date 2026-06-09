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
pub use queue::{BatchSpec, DispatchedBatch, EnqueueSpec, Queue, QueueExt};
pub use worker::Worker;

mod postgres;
pub use postgres::PostgresQueue;
