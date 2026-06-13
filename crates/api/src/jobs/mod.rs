//! Background queue jobs owned by the `web` crate.
//!
//! Job *definitions* live here (next to the services that dispatch them); the
//! binary's `src/jobs.rs` registers them with the `snaapi work` worker. Keeping
//! them in `web` lets the dispatching services (e.g.
//! [`WebhookService`](crate::services::webhook::WebhookService)) reference the
//! concrete job types without a separate crate.

pub mod import_batch;
pub mod webhook_delivery;

pub use import_batch::ImportBatchJob;
pub use webhook_delivery::WebhookDeliveryJob;
