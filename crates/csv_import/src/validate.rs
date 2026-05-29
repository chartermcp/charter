//! Strict per-row validation.
//!
//! Unlike the live POST handler, [`validate_rows`] never auto-injects field
//! values from the request context: every required field must appear in the
//! CSV with a non-empty cell. This is the "imports are not authenticated
//! sugar" contract — if a resource has `user_id` as required, the CSV has to
//! carry it explicitly.

use std::collections::HashMap;

use db::FieldRow;
use serde_json::{Map, Value};

use crate::coerce::{Coerced, coerce};
use crate::error::{RowError, RowErrors};
use crate::parse::ParsedCsv;

/// One validated row, ordered as the CSV presented it. `row_index` is
/// zero-based (excludes the header) so the API handler can stamp it on
/// `csv_import_rows.row_index` directly.
#[derive(Debug, Clone)]
pub struct ValidatedRow {
    pub row_index: usize,
    pub attributes: Map<String, Value>,
}

/// Validate every CSV row against `writable_fields`. Returns one
/// `ValidatedRow` per data row on success. Aggregates per-cell failures —
/// caller decides how many to surface.
///
/// Headers that don't match a writable field are silently dropped (they
/// surface as `unknown_headers` in [`crate::preview`]; a strict-import client
/// should call `preview` first to catch them).
pub fn validate_rows(
    parsed: &ParsedCsv,
    writable_fields: &[FieldRow],
) -> Result<Vec<ValidatedRow>, RowErrors> {
    let by_name: HashMap<&str, &FieldRow> = writable_fields
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();

    // Map each CSV column index to the field it targets (or None for
    // unknown headers).
    let column_field: Vec<Option<&FieldRow>> = parsed
        .headers
        .iter()
        .map(|h| by_name.get(h.as_str()).copied())
        .collect();

    let mut errors = RowErrors::new();
    let mut out = Vec::with_capacity(parsed.rows.len());

    for (row_index, row) in parsed.rows.iter().enumerate() {
        let mut attributes: Map<String, Value> = Map::new();
        let mut populated_field_names: Vec<&str> = Vec::new();

        for (col_idx, cell) in row.iter().enumerate() {
            let Some(field) = column_field.get(col_idx).copied().flatten() else {
                continue; // unknown header — drop silently
            };
            match coerce(cell, &field.field_type, field.enum_values.as_ref()) {
                Coerced::Value(v) => {
                    populated_field_names.push(field.name.as_str());
                    attributes.insert(field.name.clone(), v);
                }
                Coerced::Empty => {
                    if field.required && !has_usable_default(field) {
                        errors.push(RowError {
                            row_index,
                            field: field.name.clone(),
                            code: "required",
                            message: format!("`{}` must not be empty", field.name),
                        });
                    }
                }
                Coerced::Invalid { code, expected } => {
                    errors.push(RowError {
                        row_index,
                        field: field.name.clone(),
                        code,
                        message: format!("`{}` must be {expected}", field.name),
                    });
                }
            }
        }

        // Catch required fields the CSV doesn't carry a column for at all —
        // the per-column loop above only sees fields that have a header.
        for field in writable_fields {
            if !field.required || has_usable_default(field) {
                continue;
            }
            if !populated_field_names.iter().any(|n| *n == field.name) {
                errors.push(RowError {
                    row_index,
                    field: field.name.clone(),
                    code: "required",
                    message: format!("`{}` must not be empty", field.name),
                });
            }
        }

        out.push(ValidatedRow {
            row_index,
            attributes,
        });
    }

    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// Mirrors `crates/api/src/handlers/resources.rs::has_default`. A field has a
/// usable default when `default_value` is `Some(non-null)`.
const fn has_usable_default(field: &FieldRow) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}
