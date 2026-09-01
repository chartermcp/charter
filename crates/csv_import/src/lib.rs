//! CSV import logic: parse a CSV payload, map its columns to a resource's
//! fields, and validate every row. Pure logic (no HTTP) — the `server` crate
//! calls [`parse_csv`], [`preview`], and [`validate_rows`] from the import
//! handler, then dispatches a background job to insert the validated rows.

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
mod parse;
mod preview;
mod validate;

pub use error::{ImportError, RowError, RowErrors};
pub use parse::{ParsedCsv, parse_csv};
pub use preview::{
    ColumnMapping, FieldRef, FieldSpec, PreviewReport, TypeMismatch, preview, preview_with,
};
pub use validate::{ValidatedRow, validate_rows, validate_rows_with};

/// Resource field types this importer understands. Mirrors the strings stored
/// in `metadata_fields.field_type` (see `crates/metadata/src/inputs.rs`).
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
