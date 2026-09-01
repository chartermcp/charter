//! Background queue jobs owned by the `server` crate.
//!
//! Definitions live here, next to whatever dispatches them. [`worker`] is the
//! single place that says which ones a worker process actually runs.

pub mod import_batch;
pub mod ssrf;
pub mod webhook_delivery;

pub use import_batch::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
pub use webhook_delivery::WebhookDeliveryJob;

/// Every queue a job is dispatched onto, plus `"default"`.
///
/// A new job needs its queue listed here *and* a `.register::<J>()` in
/// [`worker`]. Miss either and the job silently never runs, which
/// `queues_cover_every_registered_job` below is there to catch.
pub const QUEUES: &[&str] = &[
    "default",
    <ImportBatchJob as queue::Job>::QUEUE,
    <WebhookDeliveryJob as queue::Job>::QUEUE,
];

/// Build a worker that knows how to run every job. The caller still sizes it.
#[must_use]
pub fn worker(pool: db::Pool, telemetry: otel::Handle) -> queue::Worker {
    queue::Worker::new(pool)
        .queues(QUEUES.iter().map(|q| (*q).to_owned()).collect())
        .register::<ImportBatchJob>()
        .register::<WebhookDeliveryJob>()
        .with_telemetry(telemetry)
}

#[cfg(test)]
mod tests {
    use super::{ImportBatchJob, QUEUES, WebhookDeliveryJob};

    /// A registered job's queue must be one [`super::worker`] actually polls.
    #[test]
    fn queues_cover_every_registered_job() {
        assert!(QUEUES.contains(&<ImportBatchJob as queue::Job>::QUEUE));
        assert!(QUEUES.contains(&<WebhookDeliveryJob as queue::Job>::QUEUE));
    }
}
