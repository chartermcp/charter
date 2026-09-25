use kernel::db::ResourceField;
use serde_json::Value;

use crate::coerce::{Coerced, coerce};
use crate::parse::ParsedCsv;

/// The field attributes the importer reads, borrowed from whatever the caller
/// has.
///
/// Lets a caller preview or validate against fields that aren't in the
/// database yet — a `ResourceField` would need an id and timestamps it can't
/// invent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools)] // mirrors ResourceField columns 1:1
pub struct FieldSpec<'a> {
    pub name: &'a str,
    pub field_type: &'a str,
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub display_name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub default_value: Option<&'a Value>,
    pub enum_values: Option<&'a Value>,
    pub validations: Option<&'a Value>,
}

impl<'a> From<&'a ResourceField> for FieldSpec<'a> {
    fn from(field: &'a ResourceField) -> Self {
        Self {
            name: field.name.as_str(),
            field_type: field.field_type.as_str(),
            required: field.required,
            sortable: field.sortable,
            searchable: field.searchable,
            unique: field.is_unique,
            display_name: field.display_name.as_deref(),
            description: field.description.as_deref(),
            content_type: field.content_type.as_deref(),
            default_value: field.default_value.as_ref(),
            enum_values: field.enum_values.as_ref(),
            validations: field.validations.as_ref(),
        }
    }
}

/// Lightweight projection of a `ResourceField` for `PreviewReport`. Holds the
/// pieces the client needs to render a mapping UI and decide how to prepare
/// the CSV.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools)] // mirrors ResourceField columns 1:1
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
    fn from_spec(field: &FieldSpec<'_>) -> Self {
        Self {
            name: field.name.to_owned(),
            field_type: field.field_type.to_owned(),
            required: field.required,
            sortable: field.sortable,
            searchable: field.searchable,
            unique: field.unique,
            display_name: field.display_name.map(str::to_owned),
            description: field.description.map(str::to_owned),
            content_type: field.content_type.map(str::to_owned),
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

/// Build a [`PreviewReport`] for `parsed` against `writable_fields` — the
/// fields the caller's role can write.
#[must_use]
pub fn preview(parsed: &ParsedCsv, writable_fields: &[ResourceField]) -> PreviewReport {
    let specs: Vec<FieldSpec<'_>> = writable_fields.iter().map(FieldSpec::from).collect();
    preview_with(parsed, &specs)
}

/// [`preview`] against borrowed field attributes, for a caller whose fields
/// aren't `ResourceField`s — a CLI previewing a spreadsheet before creating them,
/// say.
#[must_use]
pub fn preview_with(parsed: &ParsedCsv, writable_fields: &[FieldSpec<'_>]) -> PreviewReport {
    let mut mapping = Vec::with_capacity(parsed.headers.len());

    for header in &parsed.headers {
        let field = writable_fields
            .iter()
            .find(|f| f.name == header.as_str())
            .map(FieldRef::from_spec);
        mapping.push(ColumnMapping {
            header: header.clone(),
            field,
        });
    }

    let unknown_headers = mapping
        .iter()
        .filter(|m| m.field.is_none())
        .map(|m| m.header.clone())
        .collect();

    let missing_required: Vec<String> = writable_fields
        .iter()
        .filter(|f| f.required && !parsed.headers.iter().any(|h| h == f.name))
        .map(|f| f.name.to_owned())
        .collect();

    let mut type_mismatches = Vec::new();
    for (col_idx, mapping_entry) in mapping.iter().enumerate() {
        let Some(field_ref) = mapping_entry.field.as_ref() else {
            continue;
        };
        let Some(field) = writable_fields
            .iter()
            .find(|f| f.name == field_ref.name.as_str())
        else {
            continue;
        };
        for (row_idx, row) in parsed.rows.iter().enumerate() {
            let Some(cell) = row.get(col_idx) else {
                continue;
            };
            let outcome = coerce(cell, field.field_type, field.enum_values);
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
    use kernel::db::ResourceField;
    use serde_json::json;
    use uuid::Uuid;

    use super::{FieldSpec, ParsedCsv, preview, preview_with};

    /// Minimal `ResourceField` builder; callers override individual columns with
    /// struct-update syntax (`ResourceField { required: true, ..field(...) }`).
    fn field(name: &str, field_type: &str) -> ResourceField {
        ResourceField {
            id: Uuid::new_v4(),
            field_id: Uuid::new_v4(),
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
    fn properties_writable_fields() -> Vec<ResourceField> {
        vec![
            ResourceField {
                required: true,
                sortable: true,
                searchable: true,
                ..field("title", "string")
            },
            ResourceField {
                required: true,
                sortable: true,
                ..field("price", "number")
            },
            ResourceField {
                required: true,
                sortable: true,
                ..field("bedrooms", "number")
            },
            ResourceField {
                required: true,
                sortable: true,
                ..field("bathrooms", "number")
            },
            ResourceField {
                required: true,
                sortable: true,
                enum_values: Some(json!(["house", "condo", "townhouse", "apartment"])),
                ..field("property_type", "enum")
            },
            ResourceField {
                required: true,
                sortable: true,
                default_value: Some(json!("active")),
                enum_values: Some(json!(["active", "pending", "sold"])),
                ..field("status", "enum")
            },
            ResourceField {
                required: true,
                searchable: true,
                ..field("address", "string")
            },
            ResourceField {
                required: true,
                sortable: true,
                searchable: true,
                ..field("city", "string")
            },
            ResourceField {
                required: true,
                sortable: true,
                enum_values: Some(json!(["TX", "CA"])),
                ..field("state", "enum")
            },
            ResourceField {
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

    /// The borrowed form is what a caller uses before the fields exist in the
    /// database, so it has to report exactly what the `ResourceField` form does.
    #[test]
    fn preview_with_matches_preview_over_equivalent_rows() {
        let parsed = homes_csv_with_diagnostics();
        let equivalent_rows = vec![
            ResourceField {
                required: true,
                sortable: true,
                searchable: true,
                ..field("title", "string")
            },
            ResourceField {
                required: true,
                display_name: Some("Bedrooms".to_owned()),
                enum_values: Some(json!(["1", "2", "3"])),
                ..field("bedrooms", "enum")
            },
        ];
        let specs = vec![
            FieldSpec {
                name: "title",
                field_type: "string",
                required: true,
                sortable: true,
                searchable: true,
                unique: false,
                display_name: None,
                description: None,
                content_type: None,
                default_value: None,
                enum_values: None,
                validations: None,
            },
            FieldSpec {
                name: "bedrooms",
                field_type: "enum",
                required: true,
                sortable: false,
                searchable: false,
                unique: false,
                display_name: Some("Bedrooms"),
                description: None,
                content_type: None,
                default_value: None,
                enum_values: equivalent_rows[1].enum_values.as_ref(),
                validations: equivalent_rows[1].validations.as_ref(),
            },
        ];

        assert_eq!(
            preview_with(&parsed, &specs),
            preview(&parsed, &equivalent_rows)
        );
        // Not vacuous: this pair exercises the enum mismatch and the
        // unmapped-header paths.
        let report = preview_with(&parsed, &specs);
        assert!(
            report
                .type_mismatches
                .iter()
                .any(|m| m.header == "bedrooms")
        );
        assert!(report.unknown_headers.iter().any(|h| h == "price"));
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
