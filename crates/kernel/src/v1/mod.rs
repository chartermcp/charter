//! `/v1` data plane as one Tower service.
//!
//! A request is parsed into bind parameters, then one SQL statement joins the
//! registry, the caller's permission, and the resource table.

mod execute;
mod future;
mod parse;
mod service;
mod sql;

pub use future::ResponseFuture;
pub use parse::{Binds, ParseError};
pub use service::Runtime;
pub use sql::LIST_SQL_SKETCH;
