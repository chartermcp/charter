use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use db::{Jobs, Pool};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;
use uuid::Uuid;

use crate::error::Result;
use crate::job::{Job, JobContext};
use crate::queue::Queue;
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
        }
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
        } = self;

        let jobs = Jobs::new(pool.clone());
        let queue_handle = Queue::new(pool.clone());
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

            let Some(runner) = registry.get(&claimed.job_type).cloned() else {
                let msg = format!("no handler registered for `{}`", claimed.job_type);
                tracing::error!(job_id = %claimed.id, job_type = %claimed.job_type,
                    "queue.worker: unknown job_type, failing job");
                // Treat as a non-retryable failure so it lands in
                // queue_failed_jobs and stops occupying the hot path.
                if let Err(e) = jobs.fail(claimed.id, &msg, None).await {
                    tracing::error!(error = %e, "queue.worker: fail update failed");
                }
                drop(permit);
                continue;
            };

            let ctx = JobContext {
                job_id: claimed.id,
                queue: claimed.queue.clone(),
                attempt: u32::try_from(claimed.attempts).unwrap_or(u32::MAX),
                max_attempts: u32::try_from(claimed.max_attempts).unwrap_or(u32::MAX),
                pool: pool.clone(),
                queue_handle: queue_handle.clone(),
            };
            let span = tracing::info_span!(
                "queue.job",
                job_id = %claimed.id,
                job_type = %claimed.job_type,
                queue = %claimed.queue,
                attempt = claimed.attempts,
            );
            let jobs_for_task = jobs.clone();
            let runner = Arc::clone(&runner);

            in_flight.spawn(async move {
                let _permit = permit; // released on task completion
                let _enter = span.enter();
                runner(claimed, ctx, jobs_for_task).await;
            });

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
