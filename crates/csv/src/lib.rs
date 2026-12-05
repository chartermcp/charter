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
//! CSV import: parse, map columns to fields, and validate rows.
//!
//! Pure logic (no HTTP, no database types). The `/v1` import handler calls
//! [`parse_csv`] and [`preview_with`], then dispatches insert jobs. Registry
//! rows are adapted in `database::csv`.

mod coerce;
mod error;
mod parse;
mod preview;
mod validate;

pub use error::{ImportError, RowError, RowErrors};
pub use parse::{ParsedCsv, parse_csv};
pub use preview::{ColumnMapping, FieldRef, FieldSpec, PreviewReport, TypeMismatch, preview_with};
pub use validate::{ValidatedRow, validate_rows_with};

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
