//! The REST API: error documents, list queries, SQL statements and response documents.

pub mod authorized;
pub mod document;
mod error;
pub mod query;
pub mod sql;
pub mod write;

pub use error::{ApiError, ApiErrors};
