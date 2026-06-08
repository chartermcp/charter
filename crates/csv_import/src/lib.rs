//! CSV import logic: parse a CSV payload, map its columns to a resource's
//! fields, validate every row, and process row inserts as a background job.
//!
//! Parsing/validation is pure logic (no HTTP); the [`ImportBatchJob`] uses
//! `db::Postgres` directly. The `api` crate calls into the parse + validate
//! surface from the `/v1/{resource}/import` handler, and `src/jobs.rs`
//! registers `ImportBatchJob` with the worker.
//!
//! ## Surface
//!
//! - [`parse_csv`] — read a CSV reader into a [`ParsedCsv`].
//! - [`preview`] — build a [`PreviewReport`] describing column mapping,
//!   missing required fields, unknown headers, and (sampled) type mismatches.
//! - [`validate_rows`] — strict per-row coercion + validation, producing an
//!   ordered `Vec<Map<String, Value>>` ready to insert. Required fields
//!   **must** be present in the CSV; the importer never auto-injects values.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod coerce;
mod error;
mod job;
mod parse;
mod preview;
mod validate;

pub use error::{ImportError, RowError, RowErrors};
pub use job::ImportBatchJob;
pub use parse::{ParsedCsv, parse_csv};
pub use preview::{ColumnMapping, FieldRef, PreviewReport, TypeMismatch, preview};
pub use validate::{ValidatedRow, validate_rows};

/// Resource field types this importer understands. Mirrors the strings stored
/// in `fields.field_type` (see `crates/metadata/src/inputs.rs`).
pub const SUPPORTED_FIELD_TYPES: &[&str] = &[
    "string",
    "text",
    "number",
    "boolean",
    "datetime",
    "timestamp",
    "uuid",
    "relation",
    "enum",
    "json",
];
