use std::collections::HashMap;
use std::sync::Arc;

use db::{ClaimedJob, Jobs};
use futures::future::BoxFuture;

use crate::error::JobError;
use crate::job::{Job, JobContext};

/// One per registered `Job` impl. Encapsulates payload deserialization, the
/// handler invocation, and the `complete`/`fail` finalization so the worker
/// loop only has to look up the runner by `job_type` and spawn it.
pub(crate) type Runner =
    Arc<dyn Fn(ClaimedJob, JobContext, Jobs) -> BoxFuture<'static, ()> + Send + Sync>;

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
    /// payload, invoke `J::handle`, and call `complete` / `fail` on the `Jobs`
    /// handle depending on the outcome. The worker treats every job uniformly
    /// once it has the right `Runner`.
    fn make_runner<J: Job>() -> Runner {
        Arc::new(move |claimed: ClaimedJob, ctx: JobContext, jobs: Jobs| {
            Box::pin(async move {
                let id = claimed.id;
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
                    }
                    Err(err) => {
                        let retry_in =
                            (attempt < max_attempts).then(|| J::backoff(attempt).as_secs_f64());
                        if retry_in.is_none() {
                            tracing::warn!(%id, attempt, max_attempts, error = %err,
                                "queue.worker: job permanently failed");
                        } else {
                            tracing::warn!(%id, attempt, max_attempts, error = %err,
                                "queue.worker: job failed, retrying");
                        }
                        if let Err(e) = jobs.fail(id, &err.to_string(), retry_in).await {
                            tracing::error!(%id, error = %e, "queue.worker: fail update failed");
                        }
                    }
                }
            })
        })
    }
}
