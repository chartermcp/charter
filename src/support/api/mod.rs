//! The REST API: error documents, list queries, SQL statements, response documents and OpenAPI.

pub mod authorized;
pub mod document;
mod error;
pub mod openapi;
pub mod query;
pub mod sql;
pub mod write;

pub use error::{ApiError, ApiErrors};
