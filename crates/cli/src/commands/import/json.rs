//! `--json` output shapes for `charter import`. The `csv_import` report types
//! carry no serde derives, so what goes on the wire is projected here the way
//! the HTTP import endpoint projects its preview response.

use serde::Serialize;

use super::infer::Inferred;

/// `--json` shape for `import config --apply`.
#[derive(Serialize)]
pub(super) struct ConfigImported<'a> {
    pub path: &'a str,
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted: Option<usize>,
}

/// Per-kind created / updated / unchanged / would-remain counts.
#[derive(Serialize)]
pub(super) struct KindDiff {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub would_remain: usize,
}

impl KindDiff {
    pub(super) const fn from_counts(counts: kernel::registry_config::Counts) -> Self {
        Self {
            created: counts.created,
            updated: counts.updated,
            unchanged: counts.unchanged,
            would_remain: counts.would_remain,
        }
    }
}

/// `--json` shape for `import config` without `--apply`: a live diff against
/// the database, plus the parsed config.
#[derive(Serialize)]
pub(super) struct ConfigPreview<'a> {
    pub path: &'a str,
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub would_remain: usize,
    pub resources: KindDiff,
    pub fields: KindDiff,
    pub bindings: KindDiff,
    pub permissions: KindDiff,
    pub webhooks: KindDiff,
    pub config: &'a kernel::registry_config::Config,
}

/// `--json` shape for `import excel|csv` without `--apply`: the config the run
/// would apply, plus one report per resource.
#[derive(Serialize)]
pub(super) struct Preview<'a> {
    pub path: String,
    pub config: &'a kernel::registry_config::Config,
    pub resources: Vec<ResourcePreview<'a>>,
}

#[derive(Serialize)]
pub(super) struct ResourcePreview<'a> {
    pub resource: &'a str,
    pub source: String,
    pub fields: Vec<FieldPreview<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<DataPreview<'a>>,
}

#[derive(Serialize)]
pub(super) struct FieldPreview<'a> {
    pub name: &'a str,
    pub field_type: &'a str,
    pub source_column: &'a str,
}

#[derive(Serialize)]
pub(super) struct DataPreview<'a> {
    pub total_rows: usize,
    pub unknown_headers: &'a [String],
    pub missing_required: &'a [String],
    pub type_mismatches: Vec<TypeMismatch<'a>>,
}

#[derive(Serialize)]
pub(super) struct TypeMismatch<'a> {
    pub header: &'a str,
    pub expected: &'a str,
    pub sample_row: usize,
    pub sample_value: &'a str,
}

/// `--json` shape for a real `import excel|csv` run. `imports` is empty
/// unless `--data` staged rows.
#[derive(Serialize)]
pub(super) struct Applied<'a> {
    pub path: String,
    pub resources: Vec<&'a str>,
    pub fields: usize,
    pub imports: Vec<Staged<'a>>,
}

/// One resource's staged rows, as `--data` queued them.
#[derive(Serialize)]
pub(super) struct Staged<'a> {
    pub resource: &'a str,
    pub import_id: uuid::Uuid,
    pub batch_id: uuid::Uuid,
    pub total_rows: i32,
    pub batch_count: usize,
}

pub(super) fn fields_of(inferred: &Inferred) -> Vec<FieldPreview<'_>> {
    inferred
        .fields
        .iter()
        .map(|f| FieldPreview {
            name: &f.field.name,
            field_type: f.field.ty.as_str(),
            source_column: &f.source_column,
        })
        .collect()
}

pub(super) fn data_of(report: &csv_import::PreviewReport) -> DataPreview<'_> {
    DataPreview {
        total_rows: report.total_rows,
        unknown_headers: &report.unknown_headers,
        missing_required: &report.missing_required,
        type_mismatches: report
            .type_mismatches
            .iter()
            .map(|m| TypeMismatch {
                header: &m.header,
                expected: &m.expected,
                sample_row: m.sample_row,
                sample_value: &m.sample_value,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_without_data_omits_the_data_key() {
        let doc = ResourcePreview {
            resource: "users",
            source: "sample.xlsx (Users)".to_owned(),
            fields: Vec::new(),
            data: None,
        };
        let value = serde_json::to_value(&doc).unwrap();
        assert!(
            value.get("data").is_none(),
            "no data key without --data: {value}"
        );
    }

    #[test]
    fn a_data_preview_projects_every_mismatch() {
        let report = csv_import::PreviewReport {
            mapping: Vec::new(),
            unknown_headers: vec!["extra".to_owned()],
            missing_required: Vec::new(),
            type_mismatches: vec![csv_import::TypeMismatch {
                header: "score".to_owned(),
                expected: "number".to_owned(),
                sample_row: 2,
                sample_value: "high".to_owned(),
            }],
            total_rows: 3,
        };
        let value = serde_json::to_value(data_of(&report)).unwrap();
        assert_eq!(value["total_rows"], 3);
        assert_eq!(value["unknown_headers"][0], "extra");
        assert_eq!(value["type_mismatches"][0]["sample_value"], "high");
    }

    #[test]
    fn config_imported_omits_deleted_when_not_pruning() {
        let doc = ConfigImported {
            path: "charter.yaml",
            created: 1,
            updated: 0,
            unchanged: 2,
            deleted: None,
        };
        let value = serde_json::to_value(&doc).unwrap();
        assert!(value.get("deleted").is_none(), "{value}");
        assert_eq!(value["created"], 1);
        assert_eq!(value["unchanged"], 2);
    }
}
