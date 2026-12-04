//! Re-exports [`kernel::csv_import`] so CLI and tests keep the historical
//! crate path while the implementation lives in `kernel`.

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

pub use kernel::csv_import::{
    ColumnMapping, FieldRef, FieldSpec, ImportError, ParsedCsv, PreviewReport, RowError, RowErrors,
    SUPPORTED_FIELD_TYPES, TypeMismatch, ValidatedRow, parse_csv, preview, preview_with, validate_rows,
    validate_rows_with,
};
