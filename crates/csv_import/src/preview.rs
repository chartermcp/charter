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

/// First type mismatch detected for a column (only the first is reported per
/// column, to keep the report bounded).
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
/// fields the caller's role can write): column mapping, unknown headers
/// (silently dropped on import), missing required fields, and per-column
/// type mismatches.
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

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::FieldRow;
    use serde_json::json;
    use uuid::Uuid;

    use super::{ParsedCsv, preview};

    /// Minimal `FieldRow` builder; callers override individual columns with
    /// struct-update syntax (`FieldRow { required: true, ..field(...) }`).
    fn field(name: &str, field_type: &str) -> FieldRow {
        FieldRow {
            id: Uuid::new_v4(),
            resource_id: Uuid::new_v4(),
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    /// Mirrors the `properties` resource shape from `examples/homes.yaml`.
    fn properties_writable_fields() -> Vec<FieldRow> {
        vec![
            FieldRow {
                required: true,
                sortable: true,
                searchable: true,
                ..field("title", "string")
            },
            FieldRow {
                required: true,
                sortable: true,
                ..field("price", "number")
            },
            FieldRow {
                required: true,
                sortable: true,
                ..field("bedrooms", "number")
            },
            FieldRow {
                required: true,
                sortable: true,
                ..field("bathrooms", "number")
            },
            FieldRow {
                required: true,
                sortable: true,
                enum_values: Some(json!(["house", "condo", "townhouse", "apartment"])),
                ..field("property_type", "enum")
            },
            FieldRow {
                required: true,
                sortable: true,
                default_value: Some(json!("active")),
                enum_values: Some(json!(["active", "pending", "sold"])),
                ..field("status", "enum")
            },
            FieldRow {
                required: true,
                searchable: true,
                ..field("address", "string")
            },
            FieldRow {
                required: true,
                sortable: true,
                searchable: true,
                ..field("city", "string")
            },
            FieldRow {
                required: true,
                sortable: true,
                enum_values: Some(json!(["TX", "CA"])),
                ..field("state", "enum")
            },
            FieldRow {
                required: true,
                ..field("zip_code", "string")
            },
        ]
    }

    /// One unknown header (`extra_col`), one missing required column
    /// (`zip_code`), and one type mismatch (`bedrooms = "three"`).
    fn homes_csv_with_diagnostics() -> ParsedCsv {
        ParsedCsv {
            headers: [
                "title",
                "price",
                "bedrooms",
                "bathrooms",
                "property_type",
                "status",
                "address",
                "city",
                "state",
                "extra_col",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            rows: vec![
                [
                    "Sunny 3BR",
                    "750000",
                    "three",
                    "2",
                    "house",
                    "active",
                    "123 Main",
                    "Austin",
                    "TX",
                    "ignored",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                [
                    "Cozy 2BR", "400000", "2", "1", "condo", "active", "456 Oak", "Austin", "TX",
                    "whatever",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ],
        }
    }

    #[test]
    fn reports_total_row_count() {
        let parsed = homes_csv_with_diagnostics();
        let report = preview(&parsed, &properties_writable_fields());
        assert_eq!(report.total_rows, 2);
    }

    #[test]
    fn flags_unknown_header() {
        let parsed = homes_csv_with_diagnostics();
        let report = preview(&parsed, &properties_writable_fields());
        assert!(
            report.unknown_headers.iter().any(|h| h == "extra_col"),
            "extra_col flagged as unknown: {:?}",
            report.unknown_headers
        );
    }

    #[test]
    fn flags_missing_required_column() {
        let parsed = homes_csv_with_diagnostics();
        let report = preview(&parsed, &properties_writable_fields());
        assert!(
            report.missing_required.iter().any(|f| f == "zip_code"),
            "zip_code flagged as missing: {:?}",
            report.missing_required
        );
    }

    #[test]
    fn flags_type_mismatch() {
        let parsed = homes_csv_with_diagnostics();
        let report = preview(&parsed, &properties_writable_fields());
        let mismatch = report
            .type_mismatches
            .iter()
            .find(|m| m.header == "bedrooms")
            .expect("bedrooms flagged as a type mismatch");
        assert_eq!(mismatch.sample_row, 0);
        assert_eq!(mismatch.sample_value, "three");
        assert_eq!(mismatch.expected, "number");
    }

    #[test]
    fn mapped_column_carries_full_field_metadata() {
        let parsed = homes_csv_with_diagnostics();
        let report = preview(&parsed, &properties_writable_fields());
        let title_mapping = report
            .mapping
            .iter()
            .find(|m| m.header == "title")
            .expect("title column in mapping");
        let field = title_mapping.field.as_ref().expect("title is mapped");
        assert_eq!(field.name, "title");
        assert_eq!(field.field_type, "string");
        assert!(field.required);
        assert!(field.sortable);
        assert!(field.searchable);
        assert!(!field.unique);
        // Optional fields are None when unset (no display_name on `title`).
        assert!(field.display_name.is_none());
    }
}
