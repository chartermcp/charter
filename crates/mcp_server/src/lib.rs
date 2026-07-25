//! MCP server exposing the [`db::Database`] port as tools.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::str_to_string,
    )
)]

mod router;
mod service;

pub use router::router;
pub use service::{
    DatabaseService, FilterOp, FilterParam, GetRecordParams, GetRecordResult, ListRecordsParams,
    ListRecordsResult, RecordOut, SortDirection, SortParam, ValueKind,
};
