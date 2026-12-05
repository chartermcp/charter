//! Adapt [`charter_csv`] field specs to registry [`ResourceField`] rows.
//!
//! The CSV crate stays free of database types. Callers that already hold
//! rows use these wrappers.

use charter_csv::{FieldSpec, ParsedCsv, PreviewReport, RowErrors, ValidatedRow, preview_with, validate_rows_with};

use crate::db::ResourceField;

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

/// Build a preview for rows the caller's role can write.
#[must_use]
pub fn preview(parsed: &ParsedCsv, writable_fields: &[ResourceField]) -> PreviewReport {
    let specs: Vec<FieldSpec<'_>> = writable_fields.iter().map(FieldSpec::from).collect();
    preview_with(parsed, &specs)
}

/// Validate every CSV row against `writable_fields`.
///
/// # Errors
///
/// Returns the aggregated per-cell failures.
pub fn validate_rows(parsed: &ParsedCsv, writable_fields: &[ResourceField]) -> Result<Vec<ValidatedRow>, RowErrors> {
    let specs: Vec<FieldSpec<'_>> = writable_fields.iter().map(FieldSpec::from).collect();
    validate_rows_with(parsed, &specs)
}

#[cfg(test)]
mod tests {
    use charter_csv::{FieldSpec, ParsedCsv, preview_with};
    use serde_json::json;

    use super::{preview, validate_rows};
    use crate::db::ResourceField;

    fn field(name: &str, field_type: &str, required: bool) -> ResourceField {
        serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "field_id": "00000000-0000-0000-0000-000000000002",
            "resource_id": "00000000-0000-0000-0000-000000000003",
            "name": name,
            "field_type": field_type,
            "required": required,
            "sortable": false,
            "searchable": false,
            "is_unique": false,
            "created_at": "2024-01-01T00:00:00Z",
            "updated_at": "2024-01-01T00:00:00Z",
        }))
        .expect("resource field")
    }

    #[test]
    fn preview_matches_charter_csv_for_the_same_attributes() {
        let parsed = ParsedCsv {
            headers: vec!["title".to_owned()],
            rows: vec![vec!["Hello".to_owned()]],
        };
        let row = field("title", "string", true);
        let spec = FieldSpec::from(&row);
        assert_eq!(
            preview(&parsed, std::slice::from_ref(&row)),
            preview_with(&parsed, &[spec])
        );
    }

    #[test]
    fn validate_rows_reports_the_kernel_enum_code() {
        let mut row = field("status", "enum", true);
        row.enum_values = Some(json!(["open", "closed"]));
        let parsed = ParsedCsv {
            headers: vec!["status".to_owned()],
            rows: vec![vec!["nope".to_owned()]],
        };
        let err = validate_rows(&parsed, &[row]).expect_err("bad enum");
        assert!(err.errors.iter().any(|e| e.field == "status" && e.code == "one_of"));
    }
}
