use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use db::Database;
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::backoff;
use crate::error::JobError;
use crate::postgres::PostgresQueue;

/// User-defined background work.
///
/// A `Job` is just a `Serialize + DeserializeOwned` struct — the payload that
/// gets stored in `queue_jobs.payload`. Implementors define `handle` (what to
/// actually do) and the worker drives the lifecycle:
///
/// 1. Dispatcher serializes the job and writes a row.
/// 2. Worker claims it via `FOR UPDATE SKIP LOCKED` and calls `handle`.
/// 3. `Ok(())` → row deleted. `Err(JobError)` → either retried with
///    [`Job::backoff`] delay, or moved to `queue_failed_jobs` once
///    `MAX_ATTEMPTS` is exhausted.
#[async_trait]
pub trait Job: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// String discriminator stored in `queue_jobs.job_type`. Must be stable
    /// across deploys and unique per `Job` impl.
    const JOB_TYPE: &'static str;

    /// Default queue this job lands on. Override per-dispatch with
    /// [`Queue::dispatch_on`](crate::Queue::dispatch_on).
    const QUEUE: &'static str = "default";

    /// Total attempts before the job is permanently failed.
    const MAX_ATTEMPTS: i32 = 3;

    async fn handle(self, ctx: JobContext) -> Result<(), JobError>;

    /// Delay before retrying after the given (1-based) attempt failed.
    fn backoff(attempt: u32) -> Duration {
        backoff::exponential(attempt)
    }
}

/// Per-execution context handed to [`Job::handle`].
///
/// Exposes the backend-agnostic [`Database`] port (for record DML) plus the raw
/// [`Pool`] still used by repositories not yet ported to it, a [`Queue`] handle
/// (so a job can enqueue follow-up work), the optional `batch_id` this job
/// belongs to, and an [`otel::Handle`] for spans/metrics. The handle defaults
/// to [`otel::noop()`] when the worker isn't configured with telemetry, so
/// handlers can always call it directly without branching on an `Option`.
#[derive(Clone)]
pub struct JobContext {
    pub job_id: Uuid,
    pub queue: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub batch_id: Option<Uuid>,
    pub db: Arc<dyn Database>,
    pub queue_handle: PostgresQueue,
    pub telemetry: otel::Handle,
}
