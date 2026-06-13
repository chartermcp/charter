//! Central registration point for every [`queue::Job`] this binary knows how
//! to run. `snaapi work` calls [`register`] before starting the worker loop;
//! `snaapi serve` doesn't need it (handlers only dispatch, never execute).
//!
//! The job types live in `web::jobs` (next to the services that dispatch them);
//! when a new one is introduced, add a single `.register::<NewJob>()` line below
//! — that is the only edit required for the worker to start pulling it off the
//! queue.

use queue::Worker;

pub(crate) fn register(worker: Worker) -> Worker {
    worker
        .register::<web::jobs::ImportBatchJob>()
        .register::<web::jobs::WebhookDeliveryJob>()
}
