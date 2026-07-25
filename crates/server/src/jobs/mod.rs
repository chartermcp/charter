//! Background queue jobs owned by the `server` crate.
//!
//! Job *definitions* live here (next to the services that dispatch them); the
//! binary's worker registers them with `snaapi work`. Keeping them in `server`
//! lets the dispatching services (e.g.
//! [`WebhookService`](crate::services::webhook::WebhookService)) reference the
//! concrete job types without a separate crate, and lets the `api` crate expose
//! them as a thin facade (`api::jobs::ImportBatchJob = server::jobs::ImportBatchJob`).

pub mod import_batch;
pub mod webhook_delivery;

pub use import_batch::ImportBatchJob;
pub use webhook_delivery::WebhookDeliveryJob;
