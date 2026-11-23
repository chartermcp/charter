//! CSV import staging tables. `csv_imports` is the parent row created when a
//! `POST /v1/{resource}/import` request passes validation; `csv_import_rows`
//! holds one row per validated CSV row, read by the queue worker in slices.

use std::fmt::Write as _;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt, Result, Transaction, TransactionExt};

/// Lifecycle of a `csv_imports` row. Stored as Postgres `text`, not a custom
/// enum type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CsvImportStatus {
    /// Created but no jobs claimed yet.
    Pending,
    /// At least one job is running.
    Running,
    /// All rows inserted successfully.
    Succeeded,
    /// Some rows failed; others succeeded.
    Partial,
    /// Every row failed.
    Failed,
    /// Operator cancelled the batch.
    Cancelled,
}

impl CsvImportStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Per-row insert outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CsvImportRowStatus {
    Pending,
    Inserted,
    Failed,
}

impl CsvImportRowStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Inserted => "inserted",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsvImportRun {
    pub id: Uuid,
    pub resource_id: Uuid,
    pub batch_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub total_rows: i32,
    pub status: CsvImportStatus,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsvImportRow {
    pub id: Uuid,
    pub import_id: Uuid,
    pub row_index: i32,
    pub payload: Value,
    pub status: CsvImportRowStatus,
    pub error: Option<String>,
    pub inserted_record_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateCsvImport {
    pub resource_id: Uuid,
    pub created_by: Option<Uuid>,
    pub total_rows: i32,
}

#[derive(Debug, Clone)]
pub struct CreateCsvImportRow {
    pub row_index: i32,
    pub payload: Value,
}

/// Update applied to a `csv_import_rows` row after the worker tries the
/// insert. `inserted_record_id` is set only when `status = Inserted`.
#[derive(Debug, Clone)]
pub struct CsvImportRowUpdate {
    pub status: CsvImportRowStatus,
    pub error: Option<String>,
    pub inserted_record_id: Option<Uuid>,
}

/// Filter for `CsvImportRows::list`.
#[derive(Debug, Clone, Default)]
pub struct CsvImportRowsFilter {
    pub import_id: Option<Uuid>,
    pub ids: Option<Vec<Uuid>>,
    pub status: Option<CsvImportRowStatus>,
}

#[derive(Clone)]
pub struct CsvImports {
    db: Arc<dyn Database>,
}

impl CsvImports {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Insert a parent `csv_imports` row inside an existing transaction, so a
    /// worker never sees a half-populated import.
    pub async fn create_in(
        &self,
        tx: &mut dyn Transaction,
        input: &CreateCsvImport,
    ) -> Result<Uuid> {
        let ids: Vec<Uuid> = tx
            .query_as(
                r"INSERT INTO metadata_csv_imports (resource_id, created_by, total_rows, status)
                  VALUES ($1::uuid, $2::uuid, $3::int, 'pending')
                  RETURNING to_jsonb(id)",
                &[
                    json!(input.resource_id),
                    json!(input.created_by),
                    json!(input.total_rows),
                ],
            )
            .await?;
        ids.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("csv_imports insert returned no id".to_owned()).into()
        })
    }

    /// Attach the batch id once the queue has accepted it.
    pub async fn set_batch_id_in(
        &self,
        tx: &mut dyn Transaction,
        import_id: Uuid,
        batch_id: Uuid,
    ) -> Result<()> {
        tx.execute(
            r"UPDATE metadata_csv_imports SET batch_id = $2::uuid WHERE id = $1::uuid",
            &[json!(import_id), json!(batch_id)],
        )
        .await?;
        Ok(())
    }

    pub async fn find(&self, id: Uuid) -> Result<Option<CsvImportRun>> {
        let rows = self
            .db
            .query_as::<CsvImportRun>(
                r"SELECT to_jsonb(i) FROM metadata_csv_imports i WHERE i.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Update the run's status (`running`, `succeeded`, `partial`, `failed`,
    /// `cancelled`). When the new status is terminal, stamps `finished_at`.
    pub async fn set_status(&self, id: Uuid, status: CsvImportStatus) -> Result<()> {
        let finished = matches!(
            status,
            CsvImportStatus::Succeeded
                | CsvImportStatus::Partial
                | CsvImportStatus::Failed
                | CsvImportStatus::Cancelled
        );
        self.db
            .execute(
                r"UPDATE metadata_csv_imports
                  SET status = $2,
                      finished_at = CASE WHEN $3 THEN now() ELSE finished_at END
                  WHERE id = $1::uuid",
                &[json!(id), json!(status.as_str()), json!(finished)],
            )
            .await?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct CsvImportRows {
    db: Arc<dyn Database>,
}

impl CsvImportRows {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Bulk-insert validated rows in one round trip. Returns new row ids in
    /// `row_index` order so the caller can chunk them into per-job payloads.
    pub async fn create_many_in(
        &self,
        tx: &mut dyn Transaction,
        import_id: Uuid,
        rows: &[CreateCsvImportRow],
    ) -> Result<Vec<Uuid>> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        // The port binds a JSON array as a single jsonb value, not a Postgres
        // array, so expand it server-side with `jsonb_array_elements` to keep
        // the insert to one round trip.
        let elems: Vec<Value> = rows
            .iter()
            .map(|r| json!({ "idx": r.row_index, "payload": r.payload }))
            .collect();

        let ids: Vec<Uuid> = tx
            .query_as(
                r"INSERT INTO metadata_csv_import_rows (import_id, row_index, payload)
                  SELECT $1::uuid, (e->>'idx')::int, e->'payload'
                  FROM jsonb_array_elements($2::jsonb) AS e
                  ORDER BY (e->>'idx')::int
                  RETURNING to_jsonb(id)",
                &[json!(import_id), Value::Array(elems)],
            )
            .await?;

        Ok(ids)
    }

    pub async fn list(&self, filter: CsvImportRowsFilter) -> Result<Vec<CsvImportRow>> {
        let mut sql = String::from("SELECT to_jsonb(r) FROM metadata_csv_import_rows r WHERE 1=1");
        let mut params: Vec<Value> = Vec::new();
        if let Some(import_id) = filter.import_id {
            params.push(json!(import_id));
            let _ = write!(sql, " AND r.import_id = ${}::uuid", params.len());
        }
        if let Some(ids) = filter.ids {
            // `ids` binds as a jsonb array of uuid strings; expand it to a
            // `uuid[]` so `= ANY(...)` can match the `id` column.
            params.push(json!(ids));
            let _ = write!(
                sql,
                " AND r.id = ANY(ARRAY(SELECT jsonb_array_elements_text(${}::jsonb)::uuid))",
                params.len()
            );
        }
        if let Some(status) = filter.status {
            params.push(json!(status.as_str()));
            let _ = write!(sql, " AND r.status = ${}", params.len());
        }
        sql.push_str(" ORDER BY r.row_index");

        let rows = self.db.query_as::<CsvImportRow>(&sql, &params).await?;
        Ok(rows)
    }

    /// Stamp the outcome of one row's insert attempt.
    pub async fn record_outcome(&self, id: Uuid, update: &CsvImportRowUpdate) -> Result<()> {
        self.db
            .execute(
                r"UPDATE metadata_csv_import_rows
                  SET status = $2,
                      error = $3,
                      inserted_record_id = $4::uuid
                  WHERE id = $1::uuid",
                &[
                    json!(id),
                    json!(update.status.as_str()),
                    json!(update.error),
                    json!(update.inserted_record_id),
                ],
            )
            .await?;
        Ok(())
    }

    /// Same as [`Self::record_outcome`], but inside an existing transaction —
    /// lets a caller land the resource-table insert and this status write
    /// together, so a failure here can't leave the row `Pending` with the
    /// record already inserted.
    pub async fn record_outcome_in(
        &self,
        tx: &mut dyn Transaction,
        id: Uuid,
        update: &CsvImportRowUpdate,
    ) -> Result<()> {
        tx.execute(
            r"UPDATE metadata_csv_import_rows
              SET status = $2,
                  error = $3,
                  inserted_record_id = $4::uuid
              WHERE id = $1::uuid",
            &[
                json!(id),
                json!(update.status.as_str()),
                json!(update.error),
                json!(update.inserted_record_id),
            ],
        )
        .await?;
        Ok(())
    }

    /// `(inserted, failed)` counts for a single import. Used to decide the
    /// final `metadata_csv_imports.status` once the batch finishes.
    pub async fn outcome_counts(&self, import_id: Uuid) -> Result<(i64, i64)> {
        // The port reads one jsonb column per row, so pack both counts into a
        // single jsonb array and deserialize it as a tuple.
        let rows = self
            .db
            .query_as::<(i64, i64)>(
                r"SELECT jsonb_build_array(
                        COUNT(*) FILTER (WHERE status = 'inserted')::bigint,
                        COUNT(*) FILTER (WHERE status = 'failed')::bigint
                    )
                  FROM metadata_csv_import_rows
                  WHERE import_id = $1::uuid",
                &[json!(import_id)],
            )
            .await?;
        Ok(rows.into_iter().next().unwrap_or((0, 0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_status_serde_roundtrips_db_strings() {
        for (raw, expected) in [
            ("pending", CsvImportStatus::Pending),
            ("running", CsvImportStatus::Running),
            ("succeeded", CsvImportStatus::Succeeded),
            ("partial", CsvImportStatus::Partial),
            ("failed", CsvImportStatus::Failed),
            ("cancelled", CsvImportStatus::Cancelled),
        ] {
            let got: CsvImportStatus = serde_json::from_value(json!(raw)).unwrap();
            assert_eq!(got, expected);
            assert_eq!(serde_json::to_value(expected).unwrap(), json!(raw));
        }
    }

    #[test]
    fn import_row_status_serde_roundtrips_db_strings() {
        for (raw, expected) in [
            ("pending", CsvImportRowStatus::Pending),
            ("inserted", CsvImportRowStatus::Inserted),
            ("failed", CsvImportRowStatus::Failed),
        ] {
            let got: CsvImportRowStatus = serde_json::from_value(json!(raw)).unwrap();
            assert_eq!(got, expected);
            assert_eq!(serde_json::to_value(expected).unwrap(), json!(raw));
        }
    }
}
