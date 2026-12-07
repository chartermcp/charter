//! HTTP-layer building blocks: bearer-token parsing shared by the auth
//! extractors, plus shared query helpers and JSON:API response adapters.

pub(crate) mod bearer_token;
pub(crate) mod jsonapi;
pub(crate) mod query;

pub(crate) use jsonapi::{JsonApiRespond, Parsed, Valid, auth_validation_errors_response, validation_errors_response};
