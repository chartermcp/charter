//! Background queue jobs owned by the `server` crate.
//!
//! Job *definitions* live here, next to the services that dispatch them;
//! [`worker`] is the one place that says which of them a worker process runs
//! (`charter work`, the embedded worker under `serve --worker` / `dev`, and
//! `charter mcp`'s stdio session all go through it).

pub mod import_batch;
pub mod webhook_delivery;

pub use import_batch::ImportBatchJob;
pub use webhook_delivery::WebhookDeliveryJob;

/// Every queue a first-party job is dispatched onto, plus `"default"` for a
/// future job that doesn't override [`queue::Job::QUEUE`].
///
/// A job dispatched onto a queue not in this list sits in `queue_jobs`
/// untouched, since `queue::Worker::new` only listens on `"default"` until
/// [`worker`] adds the rest. Adding a first-party job means adding its queue
/// here *and* a `.register::<J>()` call in [`worker`]; missing either fails
/// silently, which `queues_cover_every_registered_job` below exists to catch.
pub const QUEUES: &[&str] = &[
    "default",
    <ImportBatchJob as queue::Job>::QUEUE,
    <WebhookDeliveryJob as queue::Job>::QUEUE,
];

/// Build a [`queue::Worker`] registered with every first-party job, consuming
/// [`QUEUES`]. The caller still sizes it (`.concurrency(...)`, queue subset,
/// etc.); this fixes only *which job types* it knows how to run.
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
