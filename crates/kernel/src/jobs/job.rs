use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use crate::db::Database;
use crate::ledger::Ledger;
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::jobs::backoff;
use crate::jobs::error::JobError;
use crate::jobs::queue::Queue;

/// User-defined background work: a `Serialize + DeserializeOwned` struct stored
/// in `metadata_queue_jobs.payload`.
///
/// A worker claims it, calls `handle`, and on `Err` either retries with
/// [`Job::backoff`] delay or moves it to `queue_failed_jobs` once
/// `MAX_ATTEMPTS` is exhausted.
///
/// Only ever used as a generic bound (`J: Job`), never `dyn Job`, so `handle`
/// is a native `async fn` rather than `#[async_trait]` — no per-call boxed
/// future. Written as `-> impl Future<...> + Send` rather than the `async fn`
/// shorthand so the signature carries the `Send` bound the worker relies on
/// to box the job future across its `tokio::spawn` boundary (see
/// `registry::make_runner`); implementors can still use `async fn` in the
/// `impl` block.
pub trait Job: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// String discriminator stored in `metadata_queue_jobs.job_type`. Must be stable
    /// across deploys and unique per `Job` impl.
    const JOB_TYPE: &'static str;

    /// Default queue this job lands on. Override per-dispatch with
    /// [`Queue::dispatch_on`](crate::jobs::Queue::dispatch_on).
    const QUEUE: &'static str = "default";

    /// Total attempts before the job is permanently failed.
    const MAX_ATTEMPTS: i32 = 3;

    fn handle(self, ctx: JobContext) -> impl Future<Output = Result<(), JobError>> + Send;

    /// Delay before retrying after the given (1-based) attempt failed.
    fn backoff(attempt: u32) -> Duration {
        backoff::exponential(attempt)
    }
}

/// Per-execution context handed to [`Job::handle`].
///
/// Carries the backend-agnostic [`Database`] port, a [`Queue`] handle for
/// enqueueing follow-up work, the optional `batch_id`, and an [`otel::Handle`]
/// (defaults to [`otel::noop()`] so handlers never branch on `Option`).
#[derive(Clone)]
pub struct JobContext {
    pub job_id: Uuid,
    pub queue: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub batch_id: Option<Uuid>,
    pub db: Arc<dyn Database>,
    pub queue_handle: Arc<dyn Queue>,
    pub telemetry: otel::Handle,
    /// Audit trail for mutations the job commits. Always present; appends
    /// stay best-effort inside the handler.
    pub ledger: Arc<dyn Ledger>,
}
