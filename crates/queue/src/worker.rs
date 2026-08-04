use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use db::{Batches, Database, Jobs, Pool, Postgres};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tracing::Instrument as _;
use uuid::Uuid;

use crate::error::Result;
use crate::job::{Job, JobContext};
use crate::postgres::PostgresQueue;
use crate::registry::Registry;

/// Hard upper bound on how long a single attempt may take before it becomes
/// claimable again by another worker. Picked to be longer than any reasonable
/// job; jobs that genuinely need longer should bump this in a custom builder.
const DEFAULT_VISIBILITY_SECS: f64 = 300.0;

const IDLE_INITIAL_BACKOFF: Duration = Duration::from_millis(100);
const IDLE_MAX_BACKOFF: Duration = Duration::from_secs(5);

/// Background-job runtime. Configured at startup (which queues to consume,
/// how many in-flight jobs to allow), then driven by [`Worker::run`] until
/// the provided shutdown signal fires.
#[allow(clippy::struct_field_names)] // `worker_id` is the documented forensics column name
pub struct Worker {
    pool: Pool,
    queues: Vec<String>,
    concurrency: usize,
    visibility_secs: f64,
    worker_id: String,
    registry: Registry,
    telemetry: otel::Handle,
}

impl Worker {
    pub fn new(pool: Pool) -> Self {
        Self {
            pool,
            queues: vec!["default".to_owned()],
            concurrency: 4,
            visibility_secs: DEFAULT_VISIBILITY_SECS,
            worker_id: format!("worker-{}", Uuid::new_v4()),
            registry: Registry::default(),
            telemetry: otel::noop(),
        }
    }

    /// Attach an [`otel::Handle`] so job handlers can emit metrics and spans
    /// via `ctx.telemetry`. Defaults to [`otel::noop()`], whose every method
    /// is inert, so job handlers never need to branch on whether telemetry
    /// is configured.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: otel::Handle) -> Self {
        self.telemetry = telemetry;
        self
    }

    #[must_use]
    pub fn queues(mut self, queues: Vec<String>) -> Self {
        if !queues.is_empty() {
            self.queues = queues;
        }
        self
    }

    #[must_use]
    pub const fn concurrency(mut self, n: usize) -> Self {
        self.concurrency = if n == 0 { 1 } else { n };
        self
    }

    #[must_use]
    pub const fn visibility_timeout(mut self, d: Duration) -> Self {
        self.visibility_secs = d.as_secs_f64();
        self
    }

    /// Static-dispatch registration: each call adds the runner for `J` to the
    /// internal registry. A job type that never gets registered will fail
    /// fast on claim with [`Error::UnknownJobType`].
    #[must_use]
    pub fn register<J: Job>(mut self) -> Self {
        self.registry.insert::<J>();
        self
    }

    /// Run until `shutdown` resolves. Stops claiming new jobs, then waits for
    /// every in-flight job to finish before returning.
    pub async fn run<F: Future<Output = ()> + Send>(self, shutdown: F) -> Result<()> {
        let Self {
            pool,
            queues,
            concurrency,
            visibility_secs,
            worker_id,
            registry,
            telemetry,
        } = self;

        let jobs = Jobs::new(pool.clone());
        let batches = Batches::new(pool.clone());
        let queue_handle = PostgresQueue::new(pool.clone());
        // Wrap the pool in the `Database` port once; each job context takes a
        // cheap `Arc` clone. Repositories not yet ported still take `pool`.
        let db: Arc<dyn Database> = Arc::new(Postgres::new(pool.clone()));
        let semaphore = Arc::new(Semaphore::new(concurrency));
        let mut in_flight: JoinSet<()> = JoinSet::new();
        let mut idle_backoff = IDLE_INITIAL_BACKOFF;

        tracing::info!(
            worker_id = %worker_id,
            queues = ?queues,
            concurrency,
            "queue.worker: started"
        );

        tokio::pin!(shutdown);

        loop {
            // Acquire a slot before claiming so we never pull a job we can't
            // immediately spawn. Permit drops with the spawned task.
            let permit = tokio::select! {
                biased;
                () = &mut shutdown => break,
                p = Arc::clone(&semaphore).acquire_owned() => match p {
                    Ok(p) => p,
                    Err(_) => break, // semaphore closed — treat as shutdown
                },
            };

            let claimed = tokio::select! {
                biased;
                () = &mut shutdown => break,
                res = jobs.claim(visibility_secs, &worker_id, &queues) => res,
            };

            let claimed = match claimed {
                Ok(Some(c)) => c,
                Ok(None) => {
                    drop(permit);
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = sleep(idle_backoff) => {}
                    }
                    idle_backoff = (idle_backoff * 2).min(IDLE_MAX_BACKOFF);
                    continue;
                }
                Err(e) => {
                    drop(permit);
                    tracing::error!(error = %e, "queue.worker: claim failed");
                    tokio::select! {
                        biased;
                        () = &mut shutdown => break,
                        () = sleep(idle_backoff) => {}
                    }
                    idle_backoff = (idle_backoff * 2).min(IDLE_MAX_BACKOFF);
                    continue;
                }
            };

            idle_backoff = IDLE_INITIAL_BACKOFF;

            // Drop jobs whose batch was cancelled while they were waiting.
            // `complete` deletes the row without invoking the handler, and
            // the batch counters are already settled (cancellation freezes
            // them), so this keeps `queue_jobs` from growing unbounded.
            if let Some(batch_id) = claimed.batch_id {
                match batches.is_cancelled(batch_id).await {
                    Ok(true) => {
                        tracing::info!(
                            job_id = %claimed.id,
                            %batch_id,
                            "queue.worker: skipping job — batch cancelled"
                        );
                        if let Err(e) = jobs.complete(claimed.id).await {
                            tracing::error!(error = %e, "queue.worker: complete failed");
                        }
                        drop(permit);
                        continue;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        tracing::warn!(error = %e, %batch_id,
                            "queue.worker: batch cancellation check failed; running job anyway");
                    }
                }
            }

            let Some(runner) = registry.get(&claimed.job_type).cloned() else {
                let msg = format!("no handler registered for `{}`", claimed.job_type);
                tracing::error!(job_id = %claimed.id, job_type = %claimed.job_type,
                    "queue.worker: unknown job_type, failing job");
                // Treat as a non-retryable failure so it lands in
                // queue_failed_jobs and stops occupying the hot path. The
                // batch (if any) records this as a terminal failure.
                let batch_id_for_unknown = claimed.batch_id;
                let id = claimed.id;
                if let Err(e) = jobs.fail(id, &msg, None).await {
                    tracing::error!(error = %e, "queue.worker: fail update failed");
                }
                if let Some(batch_id) = batch_id_for_unknown {
                    if let Err(e) = batches.record_failure(batch_id, id).await {
                        tracing::error!(error = %e, %batch_id,
                            "queue.worker: batch record_failure failed");
                    }
                }
                drop(permit);
                continue;
            };

            let ctx = JobContext {
                job_id: claimed.id,
                queue: claimed.queue.clone(),
                attempt: u32::try_from(claimed.attempts).unwrap_or(u32::MAX),
                max_attempts: u32::try_from(claimed.max_attempts).unwrap_or(u32::MAX),
                batch_id: claimed.batch_id,
                db: Arc::clone(&db),
                queue_handle: queue_handle.clone(),
                telemetry: Arc::clone(&telemetry),
            };
            let span = tracing::info_span!(
                "queue.job",
                job_id = %claimed.id,
                job_type = %claimed.job_type,
                queue = %claimed.queue,
                attempt = claimed.attempts,
                batch_id = ?claimed.batch_id,
            );
            let jobs_for_task = jobs.clone();
            let batches_for_task = batches.clone();
            let runner = Arc::clone(&runner);

            in_flight.spawn(
                async move {
                    let _permit = permit; // released on task completion
                    runner(claimed, ctx, jobs_for_task, batches_for_task).await;
                }
                .instrument(span),
            );

            // Reap completed tasks opportunistically so JoinSet doesn't grow.
            while in_flight.try_join_next().is_some() {}
        }

        tracing::info!(worker_id = %worker_id, in_flight = in_flight.len(),
            "queue.worker: draining");
        while in_flight.join_next().await.is_some() {}
        tracing::info!(worker_id = %worker_id, "queue.worker: stopped");

        Ok(())
    }
}
