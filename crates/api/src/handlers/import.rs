//! `POST /v1/{resource}/import`
//!
//! Two actions, multiplexed on a `multipart/form-data` field named `action`:
//!
//! - `preview` — synchronously analyze the uploaded CSV against the resource
//!   schema (visible to the caller) and return a structured preview report.
//! - `import`  — validate every row strictly (no auto-injection of any field
//!   from the request principal); if every row is valid, stage the rows in
//!   `csv_imports`/`csv_import_rows` and dispatch a Laravel-style job batch
//!   of ≤10-row inserts. Returns `202 Accepted` with the batch id.
//!
//! The `resource_context` middleware already mapped this route to
//! `Action::Import` based on the matched path, so the role/permission check
//! is done by the time we get here.

use std::time::Instant;

use axum::Extension;
use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::response::Response;
use csv_import::{ImportBatchJob, PreviewReport, RowErrors, parse_csv, preview, validate_rows};
use db::{CreateCsvImport, CreateCsvImportRow, CsvImportRows, CsvImports, Fields, FieldsFilter};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, ErrorDocument, ErrorSource, JsonApiError};

use crate::AppState;
use crate::context::{Action, ResourceContext};
use crate::handlers::middleware::MiddlewarePrincipal;

/// Soft cap on per-row validation errors surfaced in the 422 response, so a
/// garbage CSV doesn't produce a megabyte JSON body.
const ROW_ERROR_LIMIT: usize = 100;

/// One job ↔ this many CSV rows. Plan-spec value; if you change it, update
/// the docs in both the handler and `ImportBatchJob` together.
const ROWS_PER_JOB: usize = 10;

pub(crate) async fn import(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    multipart: Multipart,
) -> Response {
    let resource_name = ctx.resource.name.clone();

    state
        .otel
        .counter("csv.import.requests")
        .attr("resource", resource_name.clone())
        .inc();

    if ctx.action != Action::Import {
        tracing::error!(
            action = ctx.action.as_str(),
            "import handler invoked with unexpected action — check middleware path override"
        );
        return ErrorDocument::single(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL_ERROR",
            "Internal Server Error",
            "import handler invoked with the wrong action",
        )
        .into_response_with(StatusCode::INTERNAL_SERVER_ERROR);
    }

    let MultipartParts { action, file_bytes } = match collect_multipart(multipart).await {
        Ok(parts) => parts,
        Err(resp) => return resp,
    };

    let parsed = match parse_csv(&file_bytes[..]) {
        Ok(p) => p,
        Err(err) => {
            return ErrorDocument::single(
                StatusCode::BAD_REQUEST,
                "INVALID_CSV",
                "Bad Request",
                err.to_string(),
            )
            .into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    match action {
        ImportAction::Preview => preview_branch(&state, &ctx, &parsed, &resource_name),
        ImportAction::Import => {
            let created_by = principal.as_ref().map(|p| p.user().id);
            import_branch(state, ctx, parsed, created_by, resource_name).await
        }
    }
}

struct MultipartParts {
    action: ImportAction,
    file_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
enum ImportAction {
    Preview,
    Import,
}

async fn collect_multipart(mut multipart: Multipart) -> Result<MultipartParts, Response> {
    let mut action_raw: Option<String> = None;
    let mut file_bytes: Option<Vec<u8>> = None;

    loop {
        let field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(err) => return Err(bad_request("INVALID_MULTIPART", err.to_string())),
        };
        match field.name() {
            Some("action") => {
                action_raw = match field.text().await {
                    Ok(t) => Some(t),
                    Err(err) => return Err(bad_request("INVALID_MULTIPART", err.to_string())),
                };
            }
            Some("file") => {
                file_bytes = match field.bytes().await {
                    Ok(b) => Some(b.to_vec()),
                    Err(err) => return Err(bad_request("INVALID_MULTIPART", err.to_string())),
                };
            }
            _ => {
                // Unknown field: drain and ignore so the wire format stays
                // forward-compatible.
                drop(field.bytes().await);
            }
        }
    }

    let Some(action_raw) = action_raw else {
        return Err(bad_request(
            "MISSING_ACTION",
            "multipart form must include an `action` field (preview|import)",
        ));
    };
    let action = match action_raw.trim() {
        "preview" => ImportAction::Preview,
        "import" => ImportAction::Import,
        other => {
            return Err(bad_request(
                "INVALID_ACTION",
                format!("`action` must be `preview` or `import`, got `{other}`"),
            ));
        }
    };
    let Some(file_bytes) = file_bytes else {
        return Err(bad_request(
            "MISSING_FILE",
            "multipart form must include a `file` field with the CSV body",
        ));
    };

    Ok(MultipartParts { action, file_bytes })
}

fn bad_request(code: &'static str, detail: impl Into<String>) -> Response {
    ErrorDocument::single(StatusCode::BAD_REQUEST, code, "Bad Request", detail)
        .into_response_with(StatusCode::BAD_REQUEST)
}

fn preview_branch(
    state: &AppState,
    ctx: &ResourceContext,
    parsed: &csv_import::ParsedCsv,
    resource_name: &str,
) -> Response {
    let start = Instant::now();
    let report = preview(parsed, &ctx.allowed_fields);
    #[allow(clippy::cast_precision_loss)]
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    state
        .otel
        .histogram("csv.import.preview.duration_ms")
        .attr("resource", resource_name.to_owned())
        .record(elapsed_ms);
    preview_response(resource_name, &report)
}

fn preview_response(resource_name: &str, report: &PreviewReport) -> Response {
    #[derive(Serialize)]
    struct PreviewMapping<'a> {
        header: &'a str,
        field: Option<&'a str>,
        field_type: Option<&'a str>,
        required: Option<bool>,
    }

    let mapping: Vec<PreviewMapping<'_>> = report
        .mapping
        .iter()
        .map(|m| PreviewMapping {
            header: m.header.as_str(),
            field: m.field.as_ref().map(|f| f.name.as_str()),
            field_type: m.field.as_ref().map(|f| f.field_type.as_str()),
            required: m.field.as_ref().map(|f| f.required),
        })
        .collect();

    let data = json!({
        "type": "csv_import_preview",
        "id": resource_name,
        "attributes": {
            "mapping": mapping,
            "unknown_headers": report.unknown_headers,
            "missing_required": report.missing_required,
            "type_mismatches": report.type_mismatches.iter().map(|m| json!({
                "header": m.header,
                "expected": m.expected,
                "sample_row": m.sample_row,
                "sample_value": m.sample_value,
            })).collect::<Vec<_>>(),
            "total_rows": report.total_rows,
        },
    });

    Document::new(data).into_response_with(StatusCode::OK)
}

async fn import_branch(
    state: AppState,
    ctx: ResourceContext,
    parsed: csv_import::ParsedCsv,
    created_by: Option<Uuid>,
    resource_name: String,
) -> Response {
    // `Fields::list` is reserved for future cross-checks (e.g. flagging a
    // CSV that targets a field the caller can't write); validation only uses
    // the role-writable subset already on `ctx.allowed_fields`. The load
    // costs ~one query and keeps us honest about field state.
    if let Err(err) = Fields::new(state.auth.pool.clone())
        .list(FieldsFilter {
            resource_id: Some(ctx.resource.id),
        })
        .await
    {
        tracing::error!(error = %err, resource = %resource_name, "fields load failed");
        return internal_error();
    }

    let validated = match validate_rows(&parsed, &ctx.allowed_fields) {
        Ok(v) => v,
        Err(errs) => {
            state
                .otel
                .counter("csv.import.validation.failed")
                .attr("resource", resource_name.clone())
                .add(u64::try_from(errs.len()).unwrap_or(u64::MAX));
            return validation_failed_response(&errs);
        }
    };

    if validated.is_empty() {
        return bad_request("EMPTY_CSV", "CSV must contain at least one data row");
    }

    let Ok(total_rows) = i32::try_from(validated.len()) else {
        return ErrorDocument::single(
            StatusCode::PAYLOAD_TOO_LARGE,
            "TOO_MANY_ROWS",
            "Payload Too Large",
            "CSV exceeds maximum row count",
        )
        .into_response_with(StatusCode::PAYLOAD_TOO_LARGE);
    };

    let pool = state.auth.pool.clone();
    let (import_id, row_ids) =
        match stage_rows(&pool, ctx.resource.id, created_by, total_rows, validated).await {
            Ok(out) => out,
            Err(resp) => return resp,
        };

    let jobs: Vec<ImportBatchJob> = row_ids
        .chunks(ROWS_PER_JOB)
        .map(|chunk| ImportBatchJob {
            import_id,
            row_ids: chunk.to_vec(),
        })
        .collect();
    let batch_count = jobs.len();

    let batch_name = format!("import:{resource_name}");
    let batch_options = json!({
        "import_id": import_id,
        "resource": resource_name,
    });

    let dispatched = match state
        .queue
        .dispatch_batch(&batch_name, jobs, batch_options)
        .await
    {
        Ok(d) => d,
        Err(err) => {
            tracing::error!(error = %err, "dispatch_batch failed");
            return internal_error();
        }
    };

    if let Err(resp) = stamp_batch_id(&pool, import_id, dispatched.batch_id).await {
        return resp;
    }

    state
        .otel
        .counter("csv.import.batches.dispatched")
        .attr("resource", resource_name.clone())
        .inc();
    state
        .otel
        .histogram("csv.import.rows.queued")
        .attr("resource", resource_name.clone())
        .record(f64::from(total_rows));

    let response = json!({
        "type": "csv_import",
        "id": import_id,
        "attributes": {
            "batch_id": dispatched.batch_id,
            "total_rows": total_rows,
            "batch_count": batch_count,
            "rows_per_job": ROWS_PER_JOB,
            "status": "pending",
        },
        "links": {
            "self": format!("/v1/_imports/{import_id}"),
            "batch": format!("/v1/_batches/{}", dispatched.batch_id),
        },
    });

    Document::new(response).into_response_with(StatusCode::ACCEPTED)
}

/// Persist the validated rows as one `csv_imports` row + N `csv_import_rows`
/// rows in a single transaction. Returns `(import_id, row_ids)` in row-index
/// order so callers can chunk the ids into per-job slices.
async fn stage_rows(
    pool: &db::Pool,
    resource_id: Uuid,
    created_by: Option<Uuid>,
    total_rows: i32,
    validated: Vec<csv_import::ValidatedRow>,
) -> Result<(Uuid, Vec<Uuid>), Response> {
    let imports = CsvImports::new(pool.clone());
    let import_rows = CsvImportRows::new(pool.clone());

    let mut tx = pool.begin().await.map_err(|err| {
        tracing::error!(error = %err, "begin transaction failed");
        internal_error()
    })?;

    let import_id = imports
        .create_in(
            &mut tx,
            &CreateCsvImport {
                resource_id,
                created_by,
                total_rows,
            },
        )
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports insert failed");
            internal_error()
        })?;

    let row_inputs: Vec<CreateCsvImportRow> = validated
        .into_iter()
        .map(|r| CreateCsvImportRow {
            row_index: i32::try_from(r.row_index).unwrap_or(i32::MAX),
            payload: Value::Object(r.attributes),
        })
        .collect();

    let row_ids = import_rows
        .create_many_in(&mut tx, import_id, &row_inputs)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_import_rows bulk insert failed");
            internal_error()
        })?;

    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "stage commit failed");
        internal_error()
    })?;

    Ok((import_id, row_ids))
}

/// Stamp `csv_imports.batch_id` after the queue accepts the batch. Separate
/// transaction so the dispatcher can fail without leaving a half-staged
/// import row.
async fn stamp_batch_id(pool: &db::Pool, import_id: Uuid, batch_id: Uuid) -> Result<(), Response> {
    let imports = CsvImports::new(pool.clone());
    let mut tx = pool.begin().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp begin failed");
        internal_error()
    })?;
    imports
        .set_batch_id_in(&mut tx, import_id, batch_id)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports.batch_id update failed");
            internal_error()
        })?;
    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp commit failed");
        internal_error()
    })?;
    Ok(())
}

fn internal_error() -> Response {
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        "Internal Server Error",
        "import failed",
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}

fn validation_failed_response(errs: &RowErrors) -> Response {
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    let truncated = errs.errors.len() > ROW_ERROR_LIMIT;
    let mut errors: Vec<JsonApiError> = errs
        .errors
        .iter()
        .take(ROW_ERROR_LIMIT)
        .map(|e| JsonApiError {
            status: status.as_u16().to_string(),
            code: e.code,
            title: "Validation Error",
            detail: e.message.clone(),
            source: Some(ErrorSource {
                pointer: Some(format!("/data/rows/{}/{}", e.row_index, e.field)),
                parameter: None,
            }),
        })
        .collect();
    if truncated {
        errors.push(JsonApiError {
            status: status.as_u16().to_string(),
            code: "truncated",
            title: "Validation Error",
            detail: format!(
                "{} additional errors not shown (limit {ROW_ERROR_LIMIT})",
                errs.errors.len() - ROW_ERROR_LIMIT
            ),
            source: None,
        });
    }
    ErrorDocument { errors }.into_response_with(status)
}
