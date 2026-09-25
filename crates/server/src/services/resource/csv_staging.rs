//! CSV import staging: persists a strictly-validated import batch
//! (`csv_imports` + `csv_import_rows`) ahead of job dispatch, and stamps the
//! `csv_imports.batch_id` once the queue accepts the batch.

use csv_import::ValidatedRow;
use kernel::db::{CreateCsvImport, CreateCsvImportRow};
use serde_json::Value;
use uuid::Uuid;

use super::{ResourceService, ServiceError};

/// Soft cap on per-row validation errors surfaced in the 422 response, so a
/// garbage CSV doesn't produce a megabyte JSON body.
const ROW_ERROR_LIMIT: usize = 100;

/// Persist the validated rows as one `csv_imports` row + N `csv_import_rows`
/// rows in a single transaction. Returns `(import_id, row_ids)` in row order.
pub(super) async fn stage_rows(
    service: &ResourceService,
    resource_id: Uuid,
    created_by: Option<Uuid>,
    total_rows: i32,
    validated: Vec<ValidatedRow>,
) -> Result<(Uuid, Vec<Uuid>), ServiceError> {
    let mut tx = service.db.begin().await.map_err(|err| {
        tracing::error!(error = %err, "begin transaction failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;

    let import_id = service
        .csv_imports
        .create_in(
            &mut *tx,
            &CreateCsvImport {
                resource_id,
                created_by,
                total_rows,
            },
        )
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports insert failed");
            ServiceError::Internal {
                detail: "import failed",
            }
        })?;

    let row_inputs: Vec<CreateCsvImportRow> = validated
        .into_iter()
        .map(|r| CreateCsvImportRow {
            row_index: i32::try_from(r.row_index).unwrap_or(i32::MAX),
            payload: Value::Object(r.attributes),
        })
        .collect();

    let row_ids = service
        .csv_import_rows
        .create_many_in(&mut *tx, import_id, &row_inputs)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_import_rows bulk insert failed");
            ServiceError::Internal {
                detail: "import failed",
            }
        })?;

    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "stage commit failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;

    Ok((import_id, row_ids))
}

/// Stamp `csv_imports.batch_id` after the queue accepts the batch. A
/// separate transaction so a dispatch failure can't half-stage the import.
pub(super) async fn stamp_batch_id(
    service: &ResourceService,
    import_id: Uuid,
    batch_id: Uuid,
) -> Result<(), ServiceError> {
    let mut tx = service.db.begin().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp begin failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;
    service
        .csv_imports
        .set_batch_id_in(&mut *tx, import_id, batch_id)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports.batch_id update failed");
            ServiceError::Internal {
                detail: "import failed",
            }
        })?;
    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp commit failed");
        ServiceError::Internal {
            detail: "import failed",
        }
    })?;
    Ok(())
}

/// Soft cap on per-row CSV validation errors, exposed so the handler applies
/// the same truncation to the row-error list it renders.
pub(crate) const fn row_error_limit() -> usize {
    ROW_ERROR_LIMIT
}
