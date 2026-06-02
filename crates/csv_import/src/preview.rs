use db::FieldRow;

use crate::coerce::{Coerced, coerce};
use crate::parse::ParsedCsv;

/// Lightweight projection of a `FieldRow` for `PreviewReport`. Holds the
/// pieces the client needs to render a mapping UI and decide how to prepare
/// the CSV.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // mirrors FieldRow columns 1:1
pub struct FieldRef {
    pub name: String,
    pub field_type: String,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
}

impl FieldRef {
    fn from_row(field: &FieldRow) -> Self {
        Self {
            name: field.name.clone(),
            field_type: field.field_type.clone(),
            required: field.required,
            sortable: field.sortable,
            searchable: field.searchable,
            unique: field.is_unique,
            display_name: field.display_name.clone(),
            description: field.description.clone(),
            content_type: field.content_type.clone(),
        }
    }
}

/// One column → field mapping. `field` is `None` when the CSV header doesn't
/// match any field on the resource (or any field the caller can write).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMapping {
    pub header: String,
    pub field: Option<FieldRef>,
}

/// First type mismatch detected for a column.
///
/// We only report the first sample per column to keep the report bounded —
/// once one mismatch shows up, the column's mapping is clearly wrong and the
/// caller can fix it without a full row-by-row trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMismatch {
    pub header: String,
    pub expected: String,
    pub sample_row: usize,
    pub sample_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewReport {
    pub mapping: Vec<ColumnMapping>,
    pub unknown_headers: Vec<String>,
    pub missing_required: Vec<String>,
    pub type_mismatches: Vec<TypeMismatch>,
    pub total_rows: usize,
}

/// Build a [`PreviewReport`] for `parsed` against `writable_fields` (the
/// fields the caller's role can write).
///
/// - `mapping`: one entry per CSV header (in CSV order) with the matching
///   field, if any.
/// - `unknown_headers`: headers with no matching writable field. These will
///   be silently dropped on import.
/// - `missing_required`: required fields that don't appear in the CSV.
/// - `type_mismatches`: first row index per column where coercion fails.
#[must_use]
pub fn preview(parsed: &ParsedCsv, writable_fields: &[FieldRow]) -> PreviewReport {
    let mut mapping = Vec::with_capacity(parsed.headers.len());
    let mut unknown_headers = Vec::new();

    for header in &parsed.headers {
        let field = writable_fields
            .iter()
            .find(|f| f.name == *header)
            .map(FieldRef::from_row);
        if field.is_none() {
            unknown_headers.push(header.clone());
        }
        mapping.push(ColumnMapping {
            header: header.clone(),
            field,
        });
    }

    let missing_required: Vec<String> = writable_fields
        .iter()
        .filter(|f| f.required && !parsed.headers.iter().any(|h| h == &f.name))
        .map(|f| f.name.clone())
        .collect();

    let mut type_mismatches = Vec::new();
    for (col_idx, mapping_entry) in mapping.iter().enumerate() {
        let Some(field_ref) = mapping_entry.field.as_ref() else {
            continue;
        };
        let Some(field) = writable_fields.iter().find(|f| f.name == field_ref.name) else {
            continue;
        };
        for (row_idx, row) in parsed.rows.iter().enumerate() {
            let Some(cell) = row.get(col_idx) else {
                continue;
            };
            let outcome = coerce(cell, &field.field_type, field.enum_values.as_ref());
            if let Coerced::Invalid { expected, .. } = outcome {
                type_mismatches.push(TypeMismatch {
                    header: mapping_entry.header.clone(),
                    expected: expected.to_owned(),
                    sample_row: row_idx,
                    sample_value: cell.clone(),
                });
                break;
            }
        }
    }

    PreviewReport {
        mapping,
        unknown_headers,
        missing_required,
        type_mismatches,
        total_rows: parsed.rows.len(),
    }
}
