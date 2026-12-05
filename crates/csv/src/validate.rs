//! Strict per-row validation.
//!
//! Unlike the live POST handler, [`validate_rows_with`] never auto-injects field
//! values from the request context: every required field must appear in the
//! CSV with a non-empty cell.
//!
//! [`RowError`] carries only `(row_index, field, code, message)`, not a
//! JSON:API pointer — the server handler builds
//! `/data/rows/{row_index}/{field}` from these.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::coerce::{Coerced, coerce};
use super::error::{RowError, RowErrors};
use super::parse::ParsedCsv;
use super::preview::FieldSpec;

/// One validated row, ordered as the CSV presented it. `row_index` is
/// zero-based (excludes the header) so the API handler can stamp it on
/// `csv_import_rows.row_index` directly.
#[derive(Debug, Clone)]
pub struct ValidatedRow {
    pub row_index: usize,
    pub attributes: Map<String, Value>,
}

/// Validate every CSV row against borrowed field attributes, aggregating
/// per-cell failures so the caller can decide how many to surface.
///
/// Unmapped headers are silently dropped; call [`super::preview::preview_with`]
/// first to catch them as `unknown_headers`. Callers that already hold registry
/// rows adapt them in `database::csv`.
pub fn validate_rows_with(
    parsed: &ParsedCsv,
    writable_fields: &[FieldSpec<'_>],
) -> Result<Vec<ValidatedRow>, RowErrors> {
    let by_name: HashMap<&str, &FieldSpec<'_>> = writable_fields.iter().map(|f| (f.name, f)).collect();

    // Map each CSV column index to the field it targets (or None for
    // unknown headers).
    let column_field: Vec<Option<&FieldSpec<'_>>> = parsed
        .headers
        .iter()
        .map(|h| by_name.get(h.as_str()).copied())
        .collect();

    let mut errors = RowErrors::new();
    let mut out = Vec::with_capacity(parsed.rows.len());

    for (row_index, row) in parsed.rows.iter().enumerate() {
        let mut attributes: Map<String, Value> = Map::new();

        for (col_idx, cell) in row.iter().enumerate() {
            let Some(field) = column_field.get(col_idx).copied().flatten() else {
                continue; // unknown header — drop silently
            };
            match coerce(cell, field.field_type, field.enum_values) {
                Coerced::Value(v) => {
                    attributes.insert(field.name.to_owned(), v);
                }
                Coerced::Empty => {
                    if let Some(default) = field.default_value
                        && !default.is_null()
                    {
                        attributes.insert(field.name.to_owned(), default.clone());
                    } else if field.required {
                        errors.push(RowError {
                            row_index,
                            field: field.name.to_owned(),
                            code: "required",
                            message: format!("`{}` must not be empty", field.name),
                        });
                    }
                }
                Coerced::Invalid { code, expected } => {
                    errors.push(RowError {
                        row_index,
                        field: field.name.to_owned(),
                        code,
                        message: format!("`{}` must be {expected}", field.name),
                    });
                }
            }
        }

        // Catch required fields the CSV doesn't carry a column for at all —
        // the per-column loop above only sees fields that have a header.
        for field in writable_fields {
            if !attributes.contains_key(field.name) {
                if let Some(default) = field.default_value
                    && !default.is_null()
                {
                    attributes.insert(field.name.to_owned(), default.clone());
                } else if field.required {
                    errors.push(RowError {
                        row_index,
                        field: field.name.to_owned(),
                        code: "required",
                        message: format!("`{}` must not be empty", field.name),
                    });
                }
            }
        }

        let mut v = kernel::validation::Validator::new();
        for field in writable_fields {
            if let Some(value) = attributes.get(field.name) {
                kernel::validation::validate_named_value(
                    &mut v,
                    field.name,
                    field.field_type,
                    field.required,
                    field.enum_values,
                    field.validations,
                    value,
                );
            }
        }
        for err in v.finish().err().map(|e| e.errors).unwrap_or_default() {
            errors.push(RowError {
                row_index,
                field: err.field,
                code: err.code,
                message: err.message,
            });
        }

        out.push(ValidatedRow { row_index, attributes });
    }

    if errors.is_empty() { Ok(out) } else { Err(errors) }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{FieldSpec, ParsedCsv, validate_rows_with};

    #[expect(clippy::struct_excessive_bools)] // mirrors FieldSpec's flags
    struct OwnedField {
        name: String,
        field_type: String,
        required: bool,
        sortable: bool,
        searchable: bool,
        unique: bool,
        display_name: Option<String>,
        description: Option<String>,
        content_type: Option<String>,
        default_value: Option<Value>,
        enum_values: Option<Value>,
        validations: Option<Value>,
    }

    impl OwnedField {
        fn spec(&self) -> FieldSpec<'_> {
            FieldSpec {
                name: &self.name,
                field_type: &self.field_type,
                required: self.required,
                sortable: self.sortable,
                searchable: self.searchable,
                unique: self.unique,
                display_name: self.display_name.as_deref(),
                description: self.description.as_deref(),
                content_type: self.content_type.as_deref(),
                default_value: self.default_value.as_ref(),
                enum_values: self.enum_values.as_ref(),
                validations: self.validations.as_ref(),
            }
        }
    }

    fn field(name: &str, field_type: &str) -> OwnedField {
        OwnedField {
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
        }
    }

    fn as_specs(fields: &[OwnedField]) -> Vec<FieldSpec<'_>> {
        fields.iter().map(OwnedField::spec).collect()
    }

    /// Mirrors the `properties` resource shape from `crates/database/tests/fixtures/homes.toml`.
    /// `zip_code` is deliberately required and absent from the CSV headers
    /// below.
    fn properties_writable_fields() -> Vec<OwnedField> {
        vec![
            OwnedField {
                required: true,
                ..field("title", "string")
            },
            OwnedField {
                required: true,
                ..field("price", "number")
            },
            OwnedField {
                required: true,
                ..field("bedrooms", "number")
            },
            OwnedField {
                required: true,
                ..field("bathrooms", "number")
            },
            OwnedField {
                required: true,
                enum_values: Some(json!(["house", "condo", "townhouse", "apartment"])),
                ..field("property_type", "enum")
            },
            OwnedField {
                required: true,
                default_value: Some(json!("active")),
                enum_values: Some(json!(["active", "pending", "sold"])),
                ..field("status", "enum")
            },
            OwnedField {
                required: true,
                ..field("address", "string")
            },
            OwnedField {
                required: true,
                ..field("city", "string")
            },
            OwnedField {
                required: true,
                enum_values: Some(json!(["TX", "CA"])),
                ..field("state", "enum")
            },
            OwnedField {
                required: true,
                ..field("zip_code", "string")
            },
        ]
    }

    /// `zip_code` is missing from the header row entirely, and row 0 has an
    /// invalid `property_type` ("castle").
    fn homes_csv_missing_zip_and_bad_enum() -> ParsedCsv {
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
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            rows: vec![
                [
                    "Sunny 3BR",
                    "750000",
                    "3",
                    "2",
                    "castle",
                    "active",
                    "123 Main",
                    "Austin",
                    "TX",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                [
                    "Cozy 2BR", "400000", "2", "1", "condo", "active", "456 Oak", "Austin", "TX",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ],
        }
    }

    #[test]
    fn valid_rows_produce_ok_with_row_indices_preserved() {
        let parsed = ParsedCsv {
            headers: ["title", "price", "bedrooms", "bathrooms"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            rows: vec![
                ["A", "1", "1", "1"].into_iter().map(str::to_owned).collect(),
                ["B", "2", "2", "2"].into_iter().map(str::to_owned).collect(),
            ],
        };
        let fields = vec![
            field("title", "string"),
            field("price", "number"),
            field("bedrooms", "number"),
            field("bathrooms", "number"),
        ];
        let rows = validate_rows_with(&parsed, &as_specs(&fields)).expect("no validation errors");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].row_index, 0);
        assert_eq!(rows[1].row_index, 1);
        assert_eq!(rows[0].attributes.get("title").unwrap(), "A");
    }

    #[test]
    fn missing_column_for_required_field_errors_every_row() {
        let parsed = homes_csv_missing_zip_and_bad_enum();
        let fields = properties_writable_fields();
        let errs = validate_rows_with(&parsed, &as_specs(&fields)).expect_err("zip_code missing entirely");

        let zip_errors: Vec<_> = errs.errors.iter().filter(|e| e.field == "zip_code").collect();
        assert_eq!(
            zip_errors.len(),
            2,
            "both rows should be missing zip_code: {:?}",
            errs.errors
        );
        assert!(zip_errors.iter().all(|e| e.code == "required"));
        let mut zip_row_indices: Vec<usize> = zip_errors.iter().map(|e| e.row_index).collect();
        zip_row_indices.sort_unstable();
        assert_eq!(zip_row_indices, vec![0, 1]);
    }

    #[test]
    fn invalid_enum_cell_errors_the_offending_row_and_field() {
        let parsed = homes_csv_missing_zip_and_bad_enum();
        let fields = properties_writable_fields();
        let errs = validate_rows_with(&parsed, &as_specs(&fields)).expect_err("castle is not a property_type");

        let one_of_errors: Vec<_> = errs
            .errors
            .iter()
            .filter(|e| e.field == "property_type" && e.code == "one_of")
            .collect();
        assert_eq!(
            one_of_errors.len(),
            1,
            "exactly one `one_of` error for property_type: {:?}",
            errs.errors
        );
        assert_eq!(one_of_errors[0].row_index, 0, "row 0 has the bad enum value");

        assert!(
            errs.errors
                .iter()
                .all(|e| !(e.field == "property_type" && e.row_index == 1)),
            "row 1's property_type is valid: {:?}",
            errs.errors
        );
    }

    /// Declared rules run through `kernel::validation`, so the row error code
    /// is the kernel code, not a CSV-only spelling.
    #[test]
    fn declared_rule_uses_the_kernel_error_code() {
        let mut title = field("title", "string");
        title.validations = Some(json!([{ "rule": "minLength", "value": 3 }]));
        let parsed = ParsedCsv {
            headers: vec!["title".to_owned()],
            rows: vec![vec!["ab".to_owned()]],
        };
        let errs = validate_rows_with(&parsed, &as_specs(std::slice::from_ref(&title))).expect_err("too short");
        let mut kernel = kernel::validation::Validator::new();
        kernel::validation::validate_named_value(
            &mut kernel,
            "title",
            "string",
            false,
            None,
            title.validations.as_ref(),
            &json!("ab"),
        );
        let kernel_err = kernel.finish().expect_err("kernel min length");
        let row = errs.errors.iter().find(|e| e.field == "title").expect("title error");
        assert_eq!(row.code, kernel_err.errors[0].code);
    }
}
