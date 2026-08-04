//! Background queue jobs owned by the `server` crate.
//!
//! Job *definitions* live here (next to the services that dispatch them), and
//! [`worker`] is the one place that says which of them a worker process runs.
//! Every consumer goes through it: `charter work`, the embedded worker inside
//! `charter serve --worker` / `charter dev`, and the one alongside `charter
//! mcp`'s stdio session. Keeping the definitions in `server` lets the
//! dispatching services (e.g.
//! [`WebhookService`](crate::services::webhook::WebhookService)) reference the
//! concrete job types without a separate crate, and lets the `api` crate expose
//! them as a thin facade (`api::jobs::ImportBatchJob = server::jobs::ImportBatchJob`).

pub mod import_batch;
pub mod webhook_delivery;

pub use import_batch::ImportBatchJob;
pub use webhook_delivery::WebhookDeliveryJob;

/// Every queue a first-party job is dispatched onto, plus `"default"` for a
/// future job that doesn't override [`queue::Job::QUEUE`].
///
/// A worker has to be told this list. `queue::Worker::new` listens on
/// `"default"` alone, so a job dispatched onto `"imports"` or `"webhooks"` sits
/// in `queue_jobs` untouched until something calls `.queues(...)` with the
/// right names — which is what [`worker`] does. Adding a first-party job means
/// adding its queue here *and* a `.register::<J>()` call there; either half
/// alone fails silently, which is what `queues_cover_every_registered_job` and
/// `tests/tests/worker_registration.rs` exist to catch.
pub const QUEUES: &[&str] = &[
    "default",
    <ImportBatchJob as queue::Job>::QUEUE,
    <WebhookDeliveryJob as queue::Job>::QUEUE,
];

/// Build a [`queue::Worker`] registered with every first-party job, consuming
/// [`QUEUES`].
///
/// The caller still sizes the worker — `.concurrency(...)`,
/// `.visibility_timeout(...)` — and may narrow the queue set (`charter work
/// --queue imports`). What this fixes is *which job types* the process knows
/// how to run: a `job_type` that reaches a worker without a matching
/// `register` call is failed permanently rather than retried. `telemetry` is
/// threaded through to every job via [`queue::JobContext::telemetry`].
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

    /// The invariant every worker leans on: a registered job's queue must be
    /// one a worker built by [`super::worker`] actually polls. Cheap enough to
    /// catch the omission at `cargo test` speed rather than in a 10-second
    /// container test.
    #[test]
    fn queues_cover_every_registered_job() {
        assert!(QUEUES.contains(&<ImportBatchJob as queue::Job>::QUEUE));
        assert!(QUEUES.contains(&<WebhookDeliveryJob as queue::Job>::QUEUE));
    }
}
