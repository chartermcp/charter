//! Central registration point for every [`queue::Job`] this binary knows how
//! to run. `snaapi work` calls [`register`] before starting the worker loop;
//! `snaapi serve` doesn't need it (handlers only dispatch, never execute).
//!
//! When a new job type is introduced, implement [`queue::Job`] in its owning
//! crate, then add a single `.register::<NewJob>()` line below — that is the
//! only edit required for the worker to start pulling it off the queue.

use queue::Worker;

pub(crate) fn register(worker: Worker) -> Worker {
    worker
        .register::<csv_import::ImportBatchJob>()
        .register::<webhooks::WebhookDeliveryJob>()
}
