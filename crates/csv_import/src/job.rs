//! Background job that inserts a slice of staged CSV rows.
//!
//! The API handler stages every validated row into `csv_import_rows`, then
//! dispatches one [`ImportBatchJob`] per chunk of ≤10 rows. The worker reads
//! the rows back out, calls `db::Postgres::insert` once per row, and stamps the
//! outcome on each `csv_import_rows` row.
//!
//! Per-row insert failures do **not** fail the job — they're recorded on
//! `csv_import_rows.status = 'failed'` and the job returns `Ok(())`. The job
//! only returns `Err` when it can't even reach the DB (transient infra
//! issue), so the queue retries the whole batch via its normal exponential
//! backoff.

use std::time::Instant;

use async_trait::async_trait;
use db::Database as _;
use db::{
    AppendRecord, CsvImportRowStatus, CsvImportRowUpdate, CsvImportRows, CsvImports, Entity,
    Ledger, Postgres, PostgresLedger, Resources,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// Payload for `csv.import.batch` jobs. Carries only row ids — the actual
/// row payloads live on `csv_import_rows.payload`, so `queue_jobs.payload`
/// stays small (≤10 UUIDs per row).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportBatchJob {
    pub import_id: Uuid,
    pub row_ids: Vec<Uuid>,
}

#[async_trait]
impl queue::Job for ImportBatchJob {
    const JOB_TYPE: &'static str = "csv.import.batch";
    const QUEUE: &'static str = "imports";
    const MAX_ATTEMPTS: i32 = 3;

    async fn handle(self, ctx: queue::JobContext) -> Result<(), queue::JobError> {
        let import = match CsvImports::new(ctx.pool.clone()).find(self.import_id).await {
            Ok(Some(run)) => run,
            Ok(None) => {
                // Parent import row disappeared — treat as a permanent
                // no-op rather than a retry loop. Worker treats `Ok(())` as
                // a successful job for batch-counter purposes.
                tracing::warn!(import_id = %self.import_id, "import run not found, dropping");
                return Ok(());
            }
            Err(err) => {
                return Err(queue::JobError::msg(format!(
                    "load csv_imports({}): {err}",
                    self.import_id
                )));
            }
        };

        let resources = Resources::new(ctx.pool.clone());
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
                return Err(queue::JobError::msg(format!(
                    "load resource({}): {err}",
                    import.resource_id
                )));
            }
        };
        let resource_name = resource.resource.name;

        let rows = match CsvImportRows::new(ctx.pool.clone())
            .list(db::CsvImportRowsFilter {
                import_id: Some(self.import_id),
                ids: Some(self.row_ids.clone()),
                status: Some(CsvImportRowStatus::Pending),
            })
            .await
        {
            Ok(rs) => rs,
            Err(err) => {
                return Err(queue::JobError::msg(format!("load csv_import_rows: {err}")));
            }
        };

        let client = Postgres::new(ctx.pool.clone());
        let import_rows = CsvImportRows::new(ctx.pool.clone());
        let ledger = PostgresLedger::new(ctx.pool.clone());
        // The actor is whoever created the import run; `None` if unknown.
        let subject = import.created_by.map(|uid| Entity {
            kind: "user".to_owned(),
            id: uid.to_string(),
            label: None,
        });
        let start = Instant::now();

        for row in rows {
            match client.insert(&resource_name, &row.payload).await {
                Ok(record) => {
                    if let Err(err) = import_rows
                        .record_outcome(
                            row.id,
                            &CsvImportRowUpdate {
                                status: CsvImportRowStatus::Inserted,
                                error: None,
                                inserted_record_id: Some(record.id),
                            },
                        )
                        .await
                    {
                        tracing::error!(
                            error = %err,
                            row_id = %row.id,
                            "record_outcome (inserted) failed"
                        );
                    }
                    if let Some(otel) = ctx.otel.as_ref() {
                        otel.counter("csv.import.rows.success")
                            .attr("resource", resource_name.clone())
                            .inc();
                    }
                    // Best-effort audit entry. `idempotency_key = row.id` makes
                    // a whole-batch retry safe: the row is already stamped
                    // `Inserted` (so it won't re-insert), and a re-append with
                    // the same key is a no-op. A ledger failure must not turn a
                    // successful insert into a lost/duplicated entry, so we log
                    // and continue rather than returning `Err`.
                    if let Err(err) = ledger
                        .append(AppendRecord {
                            action: format!("{resource_name}.created"),
                            subject: subject.clone(),
                            object: Some(Entity {
                                kind: resource_name.clone(),
                                id: record.id.to_string(),
                                label: None,
                            }),
                            data: Some(json!({ "after": record.data })),
                            context: Some(json!({
                                "source": "csv.import",
                                "import_id": self.import_id,
                            })),
                            idempotency_key: Some(row.id.to_string()),
                            ..Default::default()
                        })
                        .await
                    {
                        tracing::warn!(
                            error = %err,
                            row_id = %row.id,
                            "ledger append failed"
                        );
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    if let Err(e) = import_rows
                        .record_outcome(
                            row.id,
                            &CsvImportRowUpdate {
                                status: CsvImportRowStatus::Failed,
                                error: Some(msg.clone()),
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
                    if let Some(otel) = ctx.otel.as_ref() {
                        otel.counter("csv.import.rows.failed")
                            .attr("resource", resource_name.clone())
                            .attr("error_kind", classify_db_error(&err))
                            .inc();
                    }
                    tracing::warn!(
                        row_id = %row.id,
                        import_id = %self.import_id,
                        error = %msg,
                        "import row insert failed"
                    );
                }
            }
        }

        if let Some(otel) = ctx.otel.as_ref() {
            #[allow(clippy::cast_precision_loss)]
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            otel.histogram("csv.import.job.duration_ms")
                .attr("resource", resource_name.clone())
                .record(elapsed_ms);
        }

        // Per-row failures are recorded but the job succeeds — the batch
        // counters only see "job done" and the caller can read per-row
        // status from `csv_import_rows`.
        Ok(())
    }
}

/// Coarse error bucket for the per-row `csv.import.rows.failed` counter.
/// Keeps cardinality bounded (no SQL state strings in the attribute value).
const fn classify_db_error(err: &db::DatabaseError) -> &'static str {
    match err {
        db::DatabaseError::UniqueViolation { .. } => "unique_violation",
        db::DatabaseError::ForeignKeyViolation { .. } => "foreign_key_violation",
        db::DatabaseError::NotNullViolation { .. } => "not_null_violation",
        db::DatabaseError::CheckViolation { .. } => "check_violation",
        db::DatabaseError::InvalidJsonKey(_) => "invalid_json_key",
        db::DatabaseError::Backend(_) => "backend",
    }
}
