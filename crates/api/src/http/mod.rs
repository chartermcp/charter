//! HTTP-layer building blocks shared by the handlers: JSON:API response
//! wrappers, request DTOs, and query-string parsing for the dynamic plane.

pub(crate) mod auth_inputs;
pub(crate) mod include_query;
pub(crate) mod inputs;
pub(crate) mod jsonapi;
pub(crate) mod list_query;
