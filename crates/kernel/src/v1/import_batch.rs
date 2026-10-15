//! Background job that inserts a slice of staged CSV rows.
//!
//! The API handler stages every validated row into `csv_import_rows`, then
//! dispatches one [`ImportBatchJob`] per chunk of ≤10 rows (see
//! [`ResourceService::import_dispatch`](crate::v1::resource::ResourceService)).
//!
//! Per-row insert failures do **not** fail the job — they're recorded on
//! `metadata_csv_import_rows.status = 'failed'` and the job returns `Ok(())`. The job
//! only returns `Err` when it can't reach the DB at all, so the queue retries
//! the whole batch.

use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{
    CsvImportRow, CsvImportRowStatus, CsvImportRowUpdate, CsvImportRows, CsvImports, Database,
    DatabaseError, Record, Resources, TransactionExt, safe_table_name,
};
use crate::ledger::{Activity, Entity};
use crate::v1::lifecycle::{LifecycleEvent, RecordVerb};
use crate::v1::resource::db_failure;
use crate::validation::map_db_failure;

/// One job ↔ this many CSV rows.
pub const ROWS_PER_JOB: usize = 10;

/// Largest CSV import accepted in one dispatch.
///
/// 50k rows already means 5k dispatched jobs at [`ROWS_PER_JOB`]; past that a
/// caller should split the file. Also stops `i32::try_from(rows.len())` from
/// being the only backstop, since that only trips at ~2.1B rows.
pub const MAX_IMPORT_ROWS: usize = 50_000;

/// Payload for `csv.import.batch` jobs. Carries only row ids — the actual
/// payloads live on `csv_import_rows.payload`, keeping `queue_jobs.payload` small.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportBatchJob {
    pub import_id: Uuid,
    pub row_ids: Vec<Uuid>,
    /// W3C trace context captured at dispatch, for span linking.
    /// `serde(default)` keeps pre-deploy queue rows deserializable.
    #[serde(default)]
    pub trace: Option<otel::TraceContext>,
}

impl crate::jobs::Job for ImportBatchJob {
    const JOB_TYPE: &'static str = "csv.import.batch";
    const QUEUE: &'static str = "imports";
    const MAX_ATTEMPTS: i32 = 3;

    async fn handle(self, ctx: crate::jobs::JobContext) -> Result<(), crate::jobs::JobError> {
        let import = match CsvImports::new(Arc::clone(&ctx.db))
            .find(self.import_id)
            .await
        {
            Ok(Some(run)) => run,
            Ok(None) => {
                // Parent import row disappeared — permanent no-op, not a retry.
                tracing::warn!(import_id = %self.import_id, "import run not found, dropping");
                return Ok(());
            }
            Err(err) => {
                return Err(crate::jobs::JobError::msg(format!(
                    "load csv_imports({}): {err}",
                    self.import_id
                )));
            }
        };

        let resources = Resources::new(Arc::clone(&ctx.db));
        let resource = match resources.find(&import.resource_id.to_string()).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                tracing::warn!(
                    resource_id = %import.resource_id,
                    "resource not found for import, dropping batch job"
                );
                return Ok(());
            }
            Err(err) => {
                return Err(crate::jobs::JobError::msg(format!(
                    "load resource({}): {err}",
                    import.resource_id
                )));
            }
        };
        let resource_name = resource.resource.name;

        let rows = match CsvImportRows::new(Arc::clone(&ctx.db))
            .list(crate::db::CsvImportRowsFilter {
                import_id: Some(self.import_id),
                ids: Some(self.row_ids.clone()),
                status: Some(CsvImportRowStatus::Pending),
            })
            .await
        {
            Ok(rs) => rs,
            Err(err) => {
                return Err(crate::jobs::JobError::msg(format!(
                    "load csv_import_rows: {err}"
                )));
            }
        };

        let import_rows = CsvImportRows::new(Arc::clone(&ctx.db));
        let start = Instant::now();

        // A new span parented to the dispatching request, so the batch shows
        // up in the originating trace. Must be new: the enclosing `queue.job`
        // span is already entered, and a started span's parent can no longer
        // be set.
        let scope = match self.trace.as_ref() {
            Some(trace) => ctx.telemetry.linked_span("csv.import.batch", trace),
            None => ctx.telemetry.current(),
        };
        scope.resource(&resource_name);

        scope
            .run(async {
                for row in rows {
                    match insert_and_record_outcome(&ctx.db, &import_rows, &resource_name, &row)
                        .await
                    {
                        Ok(record) => {
                            let activity = Activity::new(
                                Arc::clone(&ctx.ledger),
                                Entity {
                                    kind: "system".to_owned(),
                                    id: "csv-import".to_owned(),
                                    label: None,
                                },
                                "csv.import",
                            );
                            let lifecycle =
                                LifecycleEvent::new(resource_name.clone(), RecordVerb::Created);
                            activity
                                .record_with(
                                    lifecycle.as_str(),
                                    Entity {
                                        kind: resource_name.clone(),
                                        id: record.id.to_string(),
                                        label: None,
                                    },
                                    serde_json::json!({ "after": record.data }),
                                    serde_json::json!({ "importId": self.import_id }),
                                )
                                .await;
                            ctx.telemetry.add_to_counter(
                                "csv.import.rows.success",
                                1,
                                &[("resource", resource_name.as_str())],
                            );
                        }
                        Err(err) => {
                            // The driver message can quote the offending cell,
                            // and `metadata_csv_import_rows.error` is readable
                            // by anyone who can see the import — so only the
                            // sanitized detail is stored or logged.
                            let safe_detail = map_db_failure(&db_failure(&err)).1.detail;
                            if let Err(e) = import_rows
                                .record_outcome(
                                    row.id,
                                    &CsvImportRowUpdate {
                                        status: CsvImportRowStatus::Failed,
                                        error: Some(safe_detail.clone()),
                                        inserted_record_id: None,
                                    },
                                )
                                .await
                            {
                                tracing::error!(
                                    error = %e,
                                    row_id = %row.id,
                                    "record_outcome (failed) failed"
                                );
                            }
                            ctx.telemetry.add_to_counter(
                                "csv.import.rows.failed",
                                1,
                                &[
                                    ("resource", resource_name.as_str()),
                                    ("error_kind", classify_db_error(&err)),
                                ],
                            );
                            tracing::warn!(
                                row_id = %row.id,
                                import_id = %self.import_id,
                                error_kind = classify_db_error(&err),
                                detail = %safe_detail,
                                "import row insert failed"
                            );
                        }
                    }
                }
            })
            .await;

        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        ctx.telemetry.record_histogram(
            "csv.import.job.duration_ms",
            elapsed_ms,
            &[("resource", resource_name.as_str())],
        );

        // Per-row failures are recorded but the job itself succeeds.
        Ok(())
    }
}

/// Inserts `row` into the resource table and stamps its `csv_import_rows`
/// outcome in one transaction, so a failure between the two steps can never
/// leave the row `Pending` with the record already inserted — a retry would
/// otherwise re-select that still-`Pending` row and insert a duplicate.
async fn insert_and_record_outcome(
    db: &Arc<dyn Database>,
    import_rows: &CsvImportRows,
    resource_name: &str,
    row: &CsvImportRow,
) -> Result<Record, DatabaseError> {
    let mut tx = db.begin().await?;

    let table = safe_resource_table(resource_name)?;
    let sql = format!(
        r#"INSERT INTO "{table}" AS t (data) VALUES ($1::jsonb)
           RETURNING to_jsonb(t)"#
    );
    let inserted: Vec<Record> = tx
        .query_as(&sql, std::slice::from_ref(&row.payload))
        .await?;
    let record = inserted
        .into_iter()
        .next()
        .ok_or_else(|| DatabaseError::Internal("insert returned no row".to_owned()))?;

    import_rows
        .record_outcome_in(
            &mut *tx,
            row.id,
            &CsvImportRowUpdate {
                status: CsvImportRowStatus::Inserted,
                error: None,
                inserted_record_id: Some(record.id),
            },
        )
        .await?;

    tx.commit().await?;
    Ok(record)
}

/// The data table for `name`, refusing Charter's own `metadata_` namespace —
/// `INSERT INTO "metadata_users"` would otherwise write straight into the auth
/// table. Mirrors the guard `db`'s DDL paths apply, which isn't exported.
fn safe_resource_table(name: &str) -> Result<String, DatabaseError> {
    let safe = safe_table_name(name);
    if safe.starts_with(crate::db::RESERVED_TABLE_PREFIX) {
        return Err(DatabaseError::ReservedTableName(safe));
    }
    Ok(safe)
}

/// Coarse error bucket for the per-row `csv.import.rows.failed` counter.
/// Keeps cardinality bounded (no SQL state strings in the attribute value).
const fn classify_db_error(err: &DatabaseError) -> &'static str {
    match err {
        DatabaseError::UniqueViolation { .. } => "unique_violation",
        DatabaseError::ForeignKeyViolation { .. } => "foreign_key_violation",
        DatabaseError::NotNullViolation { .. } => "not_null_violation",
        DatabaseError::CheckViolation { .. } => "check_violation",
        DatabaseError::InvalidJsonKey(_) => "invalid_json_key",
        DatabaseError::ReservedTableName(_) => "reserved_table_name",
        DatabaseError::Backend(_) => "backend",
        DatabaseError::Internal(_) => "internal",
    }
}
