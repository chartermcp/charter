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

mod sqlite;
pub use sqlite::SqliteQueue;
