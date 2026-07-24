//! HTTP-layer building blocks shared by the handlers: request DTOs and
//! query-string parsing for the dynamic plane.
//!
//! The registry DTOs and the JSON:API response wrappers moved to
//! `server::handlers::metadata` with the rest of the `/v1/metadata` plane.

pub(crate) mod auth_inputs;
pub(crate) mod include_query;
pub(crate) mod list_query;
