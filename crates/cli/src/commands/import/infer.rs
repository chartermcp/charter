//! Turn a spreadsheet into a registry config: one resource per sheet (or per
//! CSV file), one field per column.

use std::io;
use std::path::{Path, PathBuf};

use csv_import::{FieldSpec, ParsedCsv};

use crate::excel;

/// Where a resource's rows come from, so `--data` can re-read the file once
/// the schema exists.
#[derive(Debug, Clone)]
pub(super) enum Origin {
    Excel { path: PathBuf, sheet: String },
    Csv { path: PathBuf },
}

impl Origin {
    /// How the source reads in output: `sample.xlsx (Users)` or `people.csv`.
    pub(super) fn label(&self) -> String {
        match self {
            Self::Excel { path, sheet } => format!("{} ({sheet})", path.display()),
            Self::Csv { path } => path.display().to_string(),
        }
    }
}

/// One column mapped to a field, keeping the header it came from so the
/// preview can show what a renamed field was called in the file.
///
/// `binding` carries the trivial (all-default) per-resource rule inference
/// always produces — a spreadsheet header has no way to say "required" or
/// "unique" — while `field` is the reusable definition it's attached to.
#[derive(Debug, Clone)]
pub(super) struct InferredField {
    pub field: kernel::registry_config::Field,
    pub binding: kernel::registry_config::FieldBinding,
    pub source_column: String,
}

/// One resource inferred from a sheet or a CSV file.
#[derive(Debug, Clone)]
pub(super) struct Inferred {
    pub resource: kernel::registry_config::Resource,
    pub fields: Vec<InferredField>,
    pub origin: Origin,
}

impl Inferred {
    pub(super) fn name(&self) -> &str {
        &self.resource.name
    }

    /// Re-read the source file's rows, headed by the field names the columns
    /// map to rather than the file's own headers, so the importer maps every
    /// column to the field inference created for it.
    pub(super) fn rows(&self) -> crate::Result<ParsedCsv> {
        let headers: Vec<String> = self
            .fields
            .iter()
            .map(|f| f.field.name.clone())
            .collect::<Vec<_>>();

        let rows = match &self.origin {
            Origin::Excel { path, sheet } => {
                excel::read_sheet(path, sheet)
                    .map_err(|e| parse_failed(path, &e))?
                    .rows
            }
            Origin::Csv { path } => read_csv(path)?.rows,
        };

        Ok(ParsedCsv { headers, rows })
    }
}

/// A CSV or spreadsheet that could not be parsed, named so the operator knows
/// which file to look at.
fn parse_failed(path: &Path, err: &impl std::fmt::Display) -> crate::CliError {
    crate::CliError::new(
        crate::Code::ImportParseFailed,
        format!("could not read {}", path.display()),
    )
    .with_detail(err.to_string())
}

/// Read a CSV file, naming the path in any failure — `File::open`'s own error
/// says only "No such file or directory".
fn read_csv(path: &Path) -> crate::Result<ParsedCsv> {
    let file = std::fs::File::open(path).map_err(|e| {
        crate::CliError::from(io::Error::new(e.kind(), format!("{}: {e}", path.display())))
    })?;
    csv_import::parse_csv(io::BufReader::new(file)).map_err(|e| parse_failed(path, &e))
}

/// Borrow an inferred field as the shape the importer validates against.
///
/// `enum_values` is always `None`: inference never produces an `enum` field.
pub(super) fn field_spec(field: &InferredField) -> FieldSpec<'_> {
    FieldSpec {
        name: &field.field.name,
        field_type: field.field.ty.as_str(),
        required: field.binding.required,
        sortable: field.binding.sortable,
        searchable: field.binding.searchable,
        unique: field.binding.unique,
        display_name: field.field.display_name.as_deref(),
        description: field.field.description.as_deref(),
        content_type: field.field.content_type.as_deref(),
        default_value: None,
        enum_values: None,
        validations: None,
    }
}

/// Collect every inferred resource and field into one config, ready for
/// `kernel::registry_config::Store::import`.
pub(super) fn to_config(inferred: &[Inferred]) -> kernel::registry_config::Config {
    kernel::registry_config::Config {
        resources: inferred.iter().map(|i| i.resource.clone()).collect(),
        fields: inferred
            .iter()
            .flat_map(|i| i.fields.iter().map(|f| f.field.clone()))
            .collect(),
        permissions: Vec::new(),
        webhooks: Vec::new(),
    }
}

/// Infer one resource per sheet, or just `sheet` when it's given.
///
/// `resource` renames the single selected sheet's resource; clap only accepts
/// it alongside `--sheet`.
pub(super) fn from_excel(
    path: &Path,
    sheet: Option<&str>,
    resource: Option<&str>,
) -> crate::Result<Vec<Inferred>> {
    let workbook = excel::parse(path).map_err(|e| parse_failed(path, &e))?;

    let sheets = match sheet {
        Some(wanted) => {
            // Collected before `into_iter` consumes the workbook, so the
            // failure can list what the file actually contains.
            let available = workbook
                .sheets
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let found = workbook
                .sheets
                .into_iter()
                .find(|s| s.name == wanted)
                .ok_or_else(|| {
                    crate::CliError::new(
                        crate::Code::ImportSheetNotFound,
                        format!("{} has no sheet named `{wanted}`", path.display()),
                    )
                    .with_detail(format!("sheets in this workbook: {available}"))
                    .with_step("Pass --sheet with one of the names above.")
                })?;
            vec![found]
        }
        None => workbook.sheets,
    };

    sheets
        .into_iter()
        .map(|sheet| {
            let origin = Origin::Excel {
                path: path.to_path_buf(),
                sheet: sheet.name.clone(),
            };
            let name = resource_name(resource.unwrap_or(&sheet.name), &origin)?;
            let columns = sheet
                .columns
                .into_iter()
                .map(|c| (c.name, field_type(c.ty)));
            build(name, columns, origin)
        })
        .collect()
}

/// Infer one resource from a CSV file's header row. Every column is a string:
/// a CSV carries no type information.
pub(super) fn from_csv(path: &Path, resource: Option<&str>) -> crate::Result<Vec<Inferred>> {
    let parsed = read_csv(path)?;

    let origin = Origin::Csv {
        path: path.to_path_buf(),
    };
    let stem = match resource {
        Some(name) => name.to_owned(),
        None => path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| {
                crate::CliError::new(
                    crate::Code::ImportUnusableColumn,
                    format!(
                        "{} has no file name to take a resource name from",
                        path.display()
                    ),
                )
                .with_step("Pass --resource to name the resource explicitly.")
            })?
            .to_owned(),
    };
    let name = resource_name(&stem, &origin)?;
    let columns = parsed
        .headers
        .into_iter()
        .map(|h| (h, kernel::registry_config::FieldType::String));

    Ok(vec![build(name, columns, origin)?])
}

fn build(
    name: String,
    columns: impl Iterator<Item = (String, kernel::registry_config::FieldType)>,
    origin: Origin,
) -> crate::Result<Inferred> {
    let mut fields: Vec<InferredField> = Vec::new();
    for (header, ty) in columns {
        let field_name = slugify(&header).ok_or_else(|| {
            crate::CliError::new(
                crate::Code::ImportUnusableColumn,
                format!(
                    "{}: column `{header}` has no letters or digits to name a field after",
                    origin.label()
                ),
            )
            .with_step("Rename the column in the file to something with letters or digits.")
        })?;
        if kernel::registry::rules::is_standard_column(&field_name) {
            return Err(crate::CliError::new(
                crate::Code::ImportUnusableColumn,
                format!(
                    "{}: column `{header}` maps to the field `{field_name}`, which is one of a \
                     record's own columns and would never be readable back",
                    origin.label()
                ),
            )
            .with_step("Rename the column in the file."));
        }
        if fields.iter().any(|f| f.field.name == field_name) {
            return Err(crate::CliError::new(
                crate::Code::ImportUnusableColumn,
                format!(
                    "{}: columns `{}` and `{header}` both map to the field `{field_name}`",
                    origin.label(),
                    fields
                        .iter()
                        .find(|f| f.field.name == field_name)
                        .map_or("", |f| f.source_column.as_str()),
                ),
            )
            .with_step("Rename one of them in the file."));
        }
        fields.push(InferredField {
            field: field_definition(field_name.clone(), ty, &header),
            binding: field_binding(field_name),
            source_column: header,
        });
    }

    if fields.is_empty() {
        return Err(crate::CliError::new(
            crate::Code::ImportUnusableColumn,
            format!("{} has no columns to build a resource from", origin.label()),
        )
        .with_step("Give the file a header row naming each column."));
    }

    Ok(Inferred {
        resource: kernel::registry_config::Resource {
            name,
            description: None,
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            fields: fields.iter().map(|f| f.binding.clone()).collect(),
        },
        fields,
        origin,
    })
}

/// The reusable field definition inferred for one column.
fn field_definition(
    name: String,
    ty: kernel::registry_config::FieldType,
    header: &str,
) -> kernel::registry_config::Field {
    kernel::registry_config::Field {
        // The header is worth keeping only when it isn't already the name.
        display_name: (name != header).then(|| header.to_owned()),
        name,
        ty,
        description: None,
        content_type: None,
        enum_values: Vec::new(),
        relations: None,
    }
}

/// The trivial (all-default) per-resource binding inference always produces —
/// a spreadsheet header carries no rule information beyond its name and type.
const fn field_binding(name: String) -> kernel::registry_config::FieldBinding {
    kernel::registry_config::FieldBinding {
        field: name,
        required: false,
        sortable: false,
        searchable: false,
        unique: false,
        unique_with: Vec::new(),
        default_value: serde_json::Value::Null,
        validations: Vec::new(),
        generated_from: None,
    }
}

/// A spreadsheet's number columns are all `number`; `Duration` and `Empty`
/// have no closer target than `string`.
const fn field_type(ty: excel::ColumnType) -> kernel::registry_config::FieldType {
    match ty {
        excel::ColumnType::Integer | excel::ColumnType::Float => {
            kernel::registry_config::FieldType::Number
        }
        excel::ColumnType::Boolean => kernel::registry_config::FieldType::Boolean,
        excel::ColumnType::DateTime => kernel::registry_config::FieldType::Datetime,
        excel::ColumnType::String | excel::ColumnType::Duration | excel::ColumnType::Empty => {
            kernel::registry_config::FieldType::String
        }
    }
}

fn resource_name(raw: &str, origin: &Origin) -> crate::Result<String> {
    slugify(raw).ok_or_else(|| {
        crate::CliError::new(
            crate::Code::ImportUnusableColumn,
            format!(
                "{}: `{raw}` has no letters or digits to name a resource after",
                origin.label()
            ),
        )
        .with_step("Pass --resource to name the resource explicitly.")
    })
}

/// Rewrite `raw` as a registry name: lowercase letters, digits, and
/// underscores, never starting with a digit. Uppercase can't survive because
/// a resource's data table name is lowercased. `None` when nothing usable is
/// left.
fn slugify(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.extend(ch.to_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }

    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with(|c: char| c.is_ascii_digit()) {
        return Some(format!("_{trimmed}"));
    }
    Some(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv_origin() -> Origin {
        Origin::Csv {
            path: PathBuf::from("people.csv"),
        }
    }

    #[test]
    fn slugify_lowercases_and_replaces_punctuation() {
        assert_eq!(slugify("Order Items").as_deref(), Some("order_items"));
        assert_eq!(slugify("Total ($)").as_deref(), Some("total"));
        assert_eq!(slugify("a-b/c").as_deref(), Some("a_b_c"));
    }

    #[test]
    fn slugify_collapses_and_trims_runs_of_separators() {
        assert_eq!(slugify("  spaced   out  ").as_deref(), Some("spaced_out"));
        assert_eq!(slugify("__leading__").as_deref(), Some("leading"));
    }

    #[test]
    fn slugify_prefixes_a_leading_digit() {
        assert_eq!(slugify("2024 totals").as_deref(), Some("_2024_totals"));
    }

    #[test]
    fn slugify_rejects_a_name_with_nothing_usable() {
        assert_eq!(slugify("   "), None);
        assert_eq!(slugify("!!!"), None);
        assert_eq!(slugify(""), None);
    }

    #[test]
    fn every_column_type_maps_to_a_field_type() {
        use crate::excel::ColumnType;
        use kernel::registry_config::FieldType;

        assert_eq!(field_type(ColumnType::Integer), FieldType::Number);
        assert_eq!(field_type(ColumnType::Float), FieldType::Number);
        assert_eq!(field_type(ColumnType::Boolean), FieldType::Boolean);
        assert_eq!(field_type(ColumnType::DateTime), FieldType::Datetime);
        assert_eq!(field_type(ColumnType::String), FieldType::String);
        assert_eq!(field_type(ColumnType::Duration), FieldType::String);
        assert_eq!(field_type(ColumnType::Empty), FieldType::String);
    }

    #[test]
    fn display_name_is_set_only_when_the_header_was_rewritten() {
        let columns = [
            (
                "Full Name".to_owned(),
                kernel::registry_config::FieldType::String,
            ),
            (
                "email".to_owned(),
                kernel::registry_config::FieldType::String,
            ),
        ];
        let inferred = build("people".to_owned(), columns.into_iter(), csv_origin()).unwrap();

        assert_eq!(inferred.fields[0].field.name, "full_name");
        assert_eq!(
            inferred.fields[0].field.display_name.as_deref(),
            Some("Full Name")
        );
        assert_eq!(inferred.fields[1].field.name, "email");
        assert_eq!(inferred.fields[1].field.display_name, None);
    }

    #[test]
    fn rejects_columns_that_collide_after_slugification() {
        let columns = [
            (
                "First Name".to_owned(),
                kernel::registry_config::FieldType::String,
            ),
            (
                "first name".to_owned(),
                kernel::registry_config::FieldType::String,
            ),
        ];
        let err = build("people".to_owned(), columns.into_iter(), csv_origin()).unwrap_err();
        assert!(
            err.to_string().contains("first_name"),
            "error names the colliding field: {err}"
        );
    }

    /// The registry refuses a field named after one of a record's own
    /// columns, so catch it here — before any database work, and while
    /// `--preview` can still report it.
    #[test]
    fn rejects_a_column_named_after_a_record_column() {
        let columns = [("ID".to_owned(), kernel::registry_config::FieldType::Number)];
        let err = build("people".to_owned(), columns.into_iter(), csv_origin()).unwrap_err();

        assert_eq!(err.code(), crate::Code::ImportUnusableColumn);
        assert!(err.next_steps()[0].contains("Rename the column"), "{err}");
    }

    #[test]
    fn rejects_a_source_with_no_columns() {
        let err = build("people".to_owned(), std::iter::empty(), csv_origin()).unwrap_err();
        assert!(err.to_string().contains("no columns"), "{err}");
    }

    #[test]
    fn rejects_a_column_with_no_usable_name() {
        let columns = [("!!".to_owned(), kernel::registry_config::FieldType::String)];
        let err = build("people".to_owned(), columns.into_iter(), csv_origin()).unwrap_err();
        assert!(err.to_string().contains("`!!`"), "{err}");
    }

    #[test]
    fn to_config_flattens_every_resource_and_field() {
        let columns = [(
            "email".to_owned(),
            kernel::registry_config::FieldType::String,
        )];
        let inferred = vec![build("people".to_owned(), columns.into_iter(), csv_origin()).unwrap()];

        let cfg = to_config(&inferred);
        assert_eq!(cfg.resources.len(), 1);
        assert_eq!(cfg.fields.len(), 1);
        assert_eq!(cfg.fields[0].name, "email");
        assert_eq!(cfg.resources[0].fields.len(), 1);
        assert_eq!(cfg.resources[0].fields[0].field, "email");
        assert_eq!(cfg.permissions.len(), 0);
        assert_eq!(cfg.webhooks.len(), 0);
    }
}
