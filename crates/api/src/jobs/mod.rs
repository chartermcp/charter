//! Background queue job facade.
//!
//! The job *definitions* moved to the `server` crate
//! (`server::jobs::{ImportBatchJob, WebhookDeliveryJob}`) as part of US-004; the
//! data-plane write side that dispatches them now lives there too. This module
//! is a thin re-export so existing consumers — the dispatching services in this
//! crate and the worker registration in the integration tests
//! (`api::jobs::ImportBatchJob`) — keep resolving to the single canonical types.

pub use server::jobs::{ImportBatchJob, WebhookDeliveryJob};
