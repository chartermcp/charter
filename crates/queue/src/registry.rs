use std::collections::HashMap;
use std::sync::Arc;

use db::{Batches, ClaimedJob, Jobs};
use futures::future::BoxFuture;

use crate::error::JobError;
use crate::job::{Job, JobContext};

/// One per registered `Job` impl. Encapsulates payload deserialization, the
/// handler invocation, the `complete`/`fail` finalization, and (for batched
/// jobs) the matching batch-counter update so the worker loop only has to
/// look up the runner by `job_type` and spawn it.
pub(crate) type Runner = Arc<
    dyn Fn(ClaimedJob, JobContext, Jobs, Batches) -> BoxFuture<'static, ()> + Send + Sync,
>;

#[derive(Default, Clone)]
pub(crate) struct Registry {
    runners: HashMap<&'static str, Runner>,
}

impl Registry {
    pub(crate) fn insert<J: Job>(&mut self) {
        self.runners.insert(J::JOB_TYPE, Self::make_runner::<J>());
    }

    pub(crate) fn get(&self, job_type: &str) -> Option<&Runner> {
        self.runners.get(job_type)
    }

    /// Build the type-erased closure that runs `J` end-to-end: deserialize the
    /// payload, invoke `J::handle`, call `complete` / `fail` on the `Jobs`
    /// handle, and — for batched jobs — record the terminal outcome on the
    /// matching `queue_job_batches` row. Retries do **not** touch the batch
    /// counters; only success or permanent failure decrements `pending_jobs`.
    fn make_runner<J: Job>() -> Runner {
        Arc::new(
            move |claimed: ClaimedJob, ctx: JobContext, jobs: Jobs, batches: Batches| {
                Box::pin(async move {
                    let id = claimed.id;
                    let batch_id = claimed.batch_id;
                    let attempt = ctx.attempt;
                    let max_attempts = ctx.max_attempts;

                    let outcome: Result<(), JobError> =
                        match serde_json::from_value::<J>(claimed.payload) {
                            Ok(job) => job.handle(ctx).await,
                            Err(e) => Err(JobError::Deserialize(e.to_string())),
                        };

                    match outcome {
                        Ok(()) => {
                            if let Err(e) = jobs.complete(id).await {
                                tracing::error!(%id, error = %e, "queue.worker: complete failed");
                            }
                            if let Some(batch_id) = batch_id {
                                if let Err(e) = batches.record_success(batch_id).await {
                                    tracing::error!(%id, %batch_id, error = %e,
                                        "queue.worker: batch record_success failed");
                                }
                            }
                        }
                        Err(err) => {
                            let retry_in =
                                (attempt < max_attempts).then(|| J::backoff(attempt).as_secs_f64());
                            let permanent = retry_in.is_none();
                            if permanent {
                                tracing::warn!(%id, attempt, max_attempts, error = %err,
                                    "queue.worker: job permanently failed");
                            } else {
                                tracing::warn!(%id, attempt, max_attempts, error = %err,
                                    "queue.worker: job failed, retrying");
                            }
                            if let Err(e) = jobs.fail(id, &err.to_string(), retry_in).await {
                                tracing::error!(%id, error = %e, "queue.worker: fail update failed");
                            }
                            // Only touch the batch counters on terminal
                            // failure — Laravel's semantics: retries don't
                            // fail the batch.
                            if permanent {
                                if let Some(batch_id) = batch_id {
                                    if let Err(e) = batches.record_failure(batch_id, id).await {
                                        tracing::error!(%id, %batch_id, error = %e,
                                            "queue.worker: batch record_failure failed");
                                    }
                                }
                            }
                        }
                    }
                })
            },
        )
    }
}
