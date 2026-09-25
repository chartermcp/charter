//! `--data`: validate a source file's rows against the fields that now exist,
//! stage them in `metadata_csv_imports` / `metadata_csv_import_rows`, and
//! dispatch one job per chunk — the same path the HTTP import endpoint takes.

use std::fmt::Write as _;
use std::sync::Arc;

use csv_import::ParsedCsv;
use kernel::db::{CreateCsvImport, CreateCsvImportRow, CsvImportRows, CsvImports, Resources};
use kernel::jobs::QueueExt;
use serde_json::{Value, json};
use server::jobs::{ImportBatchJob, MAX_IMPORT_ROWS, ROWS_PER_JOB};
use uuid::Uuid;

/// Soft cap on the per-row validation errors reported, so a garbage file
/// doesn't scroll a terminal for a minute. Matches the HTTP endpoint's cap.
const ROW_ERROR_LIMIT: usize = 100;

/// What one resource's staged rows became.
pub(super) struct Staged {
    pub import_id: Uuid,
    pub batch_id: Uuid,
    pub total_rows: i32,
    pub batch_count: usize,
}

/// Stage `parsed`'s rows against the fields `resource_name` now has, then
/// queue the jobs that insert them.
///
/// All or nothing: a row that fails validation fails the whole call, before
/// anything is written.
pub(super) async fn stage(
    pool: &kernel::db::Pool,
    telemetry: &otel::Handle,
    resource_name: &str,
    parsed: &ParsedCsv,
) -> crate::Result<Staged> {
    let db = kernel::db::database_for_pool(pool, otel::noop());

    let resource = Resources::new(Arc::clone(&db))
        .find(resource_name)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(
                format!("resource `{resource_name}` not found"),
                "charter resources ls",
            )
        })?;

    let validated = csv_import::validate_rows(parsed, &resource.fields).map_err(|errs| {
        crate::CliError::new(
            crate::Code::ImportRowInvalid,
            format!("`{resource_name}` has rows that do not match its fields"),
        )
        .with_detail(row_errors(resource_name, &errs))
        .with_step("Fix the rows named above, or adjust the resource's fields to match.")
    })?;

    if validated.is_empty() {
        return Err(crate::CliError::new(
            crate::Code::ImportRowInvalid,
            format!("`{resource_name}` has no data rows to import"),
        )
        .with_step("Check the file has rows below its header."));
    }
    if validated.len() > MAX_IMPORT_ROWS {
        return Err(crate::CliError::new(
            crate::Code::ImportRowLimit,
            format!(
                "`{resource_name}` has {} rows, more than the {MAX_IMPORT_ROWS} an import accepts",
                validated.len()
            ),
        )
        .with_step(format!(
            "Split the file into batches of at most {MAX_IMPORT_ROWS} rows."
        )));
    }
    let total_rows = i32::try_from(validated.len()).map_err(crate::CliError::internal)?;

    let row_inputs: Vec<CreateCsvImportRow> = validated
        .into_iter()
        .map(|r| CreateCsvImportRow {
            row_index: i32::try_from(r.row_index).unwrap_or(i32::MAX),
            payload: Value::Object(r.attributes),
        })
        .collect();

    let mut tx = db.begin().await.map_err(crate::CliError::from)?;
    let import_id = CsvImports::new(Arc::clone(&db))
        .create_in(
            &mut *tx,
            &CreateCsvImport {
                resource_id: resource.resource.id,
                // A CLI import has no signed-in user to attribute it to.
                created_by: None,
                total_rows,
            },
        )
        .await
        .map_err(crate::CliError::from)?;
    let row_ids = CsvImportRows::new(Arc::clone(&db))
        .create_many_in(&mut *tx, import_id, &row_inputs)
        .await
        .map_err(crate::CliError::from)?;
    tx.commit().await.map_err(crate::CliError::from)?;

    let trace = telemetry.trace_context();
    let jobs: Vec<ImportBatchJob> = row_ids
        .chunks(ROWS_PER_JOB)
        .map(|chunk| ImportBatchJob {
            import_id,
            row_ids: chunk.to_vec(),
            trace: trace.clone(),
        })
        .collect();
    let batch_count = jobs.len();

    let queue: Arc<dyn kernel::jobs::Queue> = match pool {
        kernel::db::Pool::Postgres(pg) => Arc::new(kernel::jobs::PostgresQueue::new(pg.clone())),
        kernel::db::Pool::Sqlite(sq) => Arc::new(kernel::jobs::SqliteQueue::new(sq.clone())),
    };
    let dispatched = queue
        .dispatch_batch(
            &format!("import:{resource_name}"),
            jobs,
            json!({ "import_id": import_id, "resource": resource_name }),
        )
        .await
        .map_err(|e| {
            crate::CliError::new(
                crate::Code::DbQueryFailed,
                "could not queue the import jobs",
            )
            .with_detail(e.to_string())
        })?;

    // A separate transaction from the staging one, so a dispatch failure
    // can't leave the import half-written.
    let mut tx = db.begin().await.map_err(crate::CliError::from)?;
    CsvImports::new(Arc::clone(&db))
        .set_batch_id_in(&mut *tx, import_id, dispatched.batch_id)
        .await
        .map_err(crate::CliError::from)?;
    tx.commit().await.map_err(crate::CliError::from)?;

    Ok(Staged {
        import_id,
        batch_id: dispatched.batch_id,
        total_rows,
        batch_count,
    })
}

/// Render row failures as `row {n}, field {f}: {message}`, truncated at
/// [`ROW_ERROR_LIMIT`].
fn row_errors(resource_name: &str, errs: &csv_import::RowErrors) -> String {
    let mut out = format!(
        "`{resource_name}` has {} row error(s); nothing was imported",
        errs.errors.len()
    );
    for err in errs.errors.iter().take(ROW_ERROR_LIMIT) {
        let _ = write!(
            out,
            "\n\trow {}, field {}: {}",
            err.row_index, err.field, err.message
        );
    }
    if errs.errors.len() > ROW_ERROR_LIMIT {
        let _ = write!(
            out,
            "\n\t… and {} more",
            errs.errors.len() - ROW_ERROR_LIMIT
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use csv_import::{RowError, RowErrors};

    use super::{ROW_ERROR_LIMIT, row_errors};

    fn errors(count: usize) -> RowErrors {
        let mut errs = RowErrors::new();
        for row_index in 0..count {
            errs.push(RowError {
                row_index,
                field: "score".to_owned(),
                code: "invalid_number",
                message: "`score` must be a number".to_owned(),
            });
        }
        errs
    }

    #[test]
    fn row_errors_name_the_row_and_field() {
        let rendered = row_errors("users", &errors(1));
        assert!(rendered.contains("nothing was imported"), "{rendered}");
        assert!(
            rendered.contains("row 0, field score: `score` must be a number"),
            "{rendered}"
        );
    }

    #[test]
    fn row_errors_are_truncated_at_the_limit() {
        let rendered = row_errors("users", &errors(ROW_ERROR_LIMIT + 5));
        assert_eq!(rendered.lines().count(), ROW_ERROR_LIMIT + 2);
        assert!(rendered.ends_with("… and 5 more"), "{rendered}");
    }
}
