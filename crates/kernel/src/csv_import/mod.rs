//! CSV import: parse, map columns to fields, and validate rows.
//!
//! Pure logic (no HTTP). The `/v1` import handler calls [`parse_csv`],
//! [`preview`], and [`validate_rows`], then dispatches insert jobs.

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
