//! Background queue jobs owned by the `server` crate.
//!
//! Import batch jobs live in [`kernel::v1`]; webhook delivery and mail stay
//! here next to their transports. [`worker`] is the single place that says
//! which ones a worker process actually runs.

pub mod mail_send;
pub mod ssrf;
pub mod webhook_delivery;

pub use kernel::v1::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
pub use mail_send::MailSendJob;
pub use webhook_delivery::WebhookDeliveryJob;

/// Every queue a job is dispatched onto, plus `"default"`.
///
/// A new job needs its queue listed here *and* a `.register::<J>()` in
/// [`worker`]. Miss either and the job silently never runs, which
/// `queues_cover_every_registered_job` below is there to catch.
pub const QUEUES: &[&str] = &[
    "default",
    <ImportBatchJob as kernel::jobs::Job>::QUEUE,
    <WebhookDeliveryJob as kernel::jobs::Job>::QUEUE,
    <MailSendJob as kernel::jobs::Job>::QUEUE,
];

/// Build a worker that knows how to run every job. The caller still sizes it.
#[must_use]
pub fn worker(pool: kernel::db::Pool, telemetry: otel::Handle) -> kernel::jobs::Worker {
    kernel::jobs::Worker::new(pool)
        .queues(QUEUES.iter().map(|q| (*q).to_owned()).collect())
        .register::<ImportBatchJob>()
        .register::<WebhookDeliveryJob>()
        .register::<MailSendJob>()
        .with_telemetry(telemetry)
}

#[cfg(test)]
mod tests {
    use super::{ImportBatchJob, MailSendJob, QUEUES, WebhookDeliveryJob};

    /// A registered job's queue must be one [`super::worker`] actually polls.
    #[test]
    fn queues_cover_every_registered_job() {
        assert!(QUEUES.contains(&<ImportBatchJob as kernel::jobs::Job>::QUEUE));
        assert!(QUEUES.contains(&<WebhookDeliveryJob as kernel::jobs::Job>::QUEUE));
        assert!(QUEUES.contains(&<MailSendJob as kernel::jobs::Job>::QUEUE));
    }
}
