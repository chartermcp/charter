use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use crate::db::{
    Batches, BatchesStore, Database, Dialect, JobStore, Jobs, Pool, Postgres, Sqlite,
    SqliteBatches, SqliteJobs,
};
use crate::ledger::Ledger;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tracing::Instrument as _;
use uuid::Uuid;

use crate::jobs::error::Result;
use crate::jobs::job::{Job, JobContext};
use crate::jobs::postgres::PostgresQueue;
use crate::jobs::queue::Queue;
use crate::jobs::registry::Registry;
use crate::jobs::sqlite::SqliteQueue;

/// Hard upper bound on how long a single attempt may take before it becomes
/// claimable again by another worker.
const DEFAULT_VISIBILITY_SECS: f64 = 300.0;

const IDLE_INITIAL_BACKOFF: Duration = Duration::from_millis(100);
const IDLE_MAX_BACKOFF: Duration = Duration::from_secs(5);

/// Background-job runtime. Configured at startup (which queues to consume,
/// how many in-flight jobs to allow), then driven by [`Worker::run`] until
/// the provided shutdown signal fires.
#[expect(clippy::struct_field_names)] // `worker_id` is the documented forensics column name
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

    /// Register `J`'s runner. An unregistered job type fails fast on claim
    /// with [`Error::UnknownJobType`](crate::jobs::error::Error::UnknownJobType).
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

        let ledger = crate::ledger::ledger_for_pool(&pool, Arc::clone(&telemetry));

        match pool.dialect() {
            Dialect::Postgres => {
                let pg = pool
                    .as_postgres()
                    .cloned()
                    .ok_or_else(|| crate::db::Error::Internal("expected postgres pool".into()))?;
                let jobs: Arc<dyn JobStore> = Arc::new(Jobs::new(pg.clone()));
                let batches: Arc<dyn BatchesStore> = Arc::new(Batches::new(pg.clone()));
                let queue_handle: Arc<dyn Queue> = Arc::new(PostgresQueue::new(pg.clone()));
                let db: Arc<dyn Database> =
                    Arc::new(Postgres::new(pg).with_telemetry(Arc::clone(&telemetry)));
                run_loop(
                    jobs,
                    batches,
                    queue_handle,
                    db,
                    Arc::clone(&ledger),
                    queues,
                    concurrency,
                    visibility_secs,
                    worker_id,
                    registry,
                    telemetry,
                    shutdown,
                )
                .await
            }
            Dialect::Sqlite => {
                let sqlite = pool
                    .as_sqlite()
                    .cloned()
                    .ok_or_else(|| crate::db::Error::Internal("expected sqlite pool".into()))?;
                let jobs: Arc<dyn JobStore> = Arc::new(SqliteJobs::new(sqlite.clone()));
                let batches: Arc<dyn BatchesStore> = Arc::new(SqliteBatches::new(sqlite.clone()));
                let queue_handle: Arc<dyn Queue> = Arc::new(SqliteQueue::new(sqlite.clone()));
                let db: Arc<dyn Database> =
                    Arc::new(Sqlite::new(sqlite).with_telemetry(Arc::clone(&telemetry)));
                run_loop(
                    jobs,
                    batches,
                    queue_handle,
                    db,
                    ledger,
                    queues,
                    concurrency,
                    visibility_secs,
                    worker_id,
                    registry,
                    telemetry,
                    shutdown,
                )
                .await
            }
        }
    }
}

#[expect(clippy::too_many_arguments)] // mirrors the former inline Worker::run body
async fn run_loop<F: Future<Output = ()> + Send>(
    jobs: Arc<dyn JobStore>,
    batches: Arc<dyn BatchesStore>,
    queue_handle: Arc<dyn Queue>,
    db: Arc<dyn Database>,
    ledger: Arc<dyn Ledger>,
    queues: Vec<String>,
    concurrency: usize,
    visibility_secs: f64,
    worker_id: String,
    registry: Registry,
    telemetry: otel::Handle,
    shutdown: F,
) -> Result<()> {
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

        // Drop jobs whose batch was cancelled while waiting; `complete`
        // deletes the row without invoking the handler (counters are
        // already settled by cancellation).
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
            // Non-retryable: lands in queue_failed_jobs immediately.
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
            queue_handle: Arc::clone(&queue_handle),
            telemetry: Arc::clone(&telemetry),
            ledger: Arc::clone(&ledger),
        };
        let span = tracing::info_span!(
            "queue.job",
            job_id = %claimed.id,
            job_type = %claimed.job_type,
            queue = %claimed.queue,
            attempt = claimed.attempts,
            batch_id = ?claimed.batch_id,
        );
        let jobs_for_task = Arc::clone(&jobs);
        let batches_for_task = Arc::clone(&batches);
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
