//! The REST API: error documents, list queries, SQL statements, response documents, OpenAPI, and docs.

pub mod authorized;
pub mod docs;
pub mod document;
mod error;
pub mod llms;
pub mod openapi;
pub mod query;
pub mod sql;
pub mod write;

pub use error::{ApiError, ApiErrors};
