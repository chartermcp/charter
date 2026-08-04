//! Dynamic resource handlers (`/v1/{resource}` + `/import`). Thin adapters over
//! [`ResourceService`](crate::services::resource::ResourceService).
//!
//! Ported from `crates/api/src/handlers/resources.rs`. REST-style names:
//! `index`/`show`/`store`/`replace`/`update`/`destroy`/`import`.
//!
//! Each handler extracts the request (state, the middleware-supplied
//! [`ResourceContext`] + [`MiddlewarePrincipal`], path/query/body), parses the
//! query string via [`crate::http::list_query`], calls one `state.records().*`
//! method, and maps the [`ServiceError`] / success payload to a `validation`
//! JSON:API response.

use std::collections::HashMap;

use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use csv_import::{PreviewReport, RowErrors, parse_csv};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::{
    Document, ErrorDocument, ErrorSource, JsonApiError, Valid, Validate, ValidationErrors,
};

use crate::context::{Action, ResourceContext};
use crate::http::list_query;
use crate::middleware::resource_context::MiddlewarePrincipal;
use crate::services::resource::{
    ImportDispatch, ListResult, MutationResult, ServiceError, ShowResult, row_error_limit,
};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// GET /v1/{resource}
// ---------------------------------------------------------------------------

/// `GET /v1/{resource}` — list records in `resource`'s table as a JSON:API
/// collection, honoring the documented
/// `?_limit / _offset / _sort / fields / field__op=value / include=path[,…]`
/// grammar and projecting attributes to the role-allowed fields (and, if the
/// request narrows it further via `?fields=`, to that intersection).
pub(crate) async fn index(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    match scope.run(state.records().index(&ctx, &opts)).await {
        Ok(ListResult {
            data,
            included,
            limit,
            offset,
            total,
        }) => {
            scope.record_count(data.len());
            let meta = pagination_meta(limit, offset, total);
            finalize(Value::Array(data), included, Some(meta)).into_response()
        }
        Err(err) => map_error(&scope, err),
    }
}

// ---------------------------------------------------------------------------
// GET /v1/{resource}/{id}
// ---------------------------------------------------------------------------

/// `GET /v1/{resource}/{id}` — fetch a single record as a JSON:API resource,
/// projected to the caller-allowed fields. Accepts the same `?include=`
/// grammar as `index`; other query params (sort, limit, etc.) are parsed for
/// envelope consistency but have no effect on a single-row read.
pub(crate) async fn show(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Path((_, id)): Path<(String, Uuid)>,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    match scope.run(state.records().show(&ctx, &opts, id)).await {
        Ok(ShowResult { data, included }) => {
            scope.record_found(true);
            finalize(data, included, None).into_response()
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&scope, err)
        }
    }
}

// ---------------------------------------------------------------------------
// POST /v1/{resource}
// ---------------------------------------------------------------------------

/// JSON:API request envelope for `POST /v1/{resource}`:
///
/// ```json
/// { "data": { "type": "<resource>", "attributes": { ... } } }
/// ```
///
/// `Validate` is a no-op because the meaningful checks (required, type-shape,
/// enum membership) depend on the per-request `ResourceContext` and are run in
/// the service.
#[derive(Debug, Deserialize)]
pub(crate) struct StoreRequest {
    pub data: StoreData,
}

/// JSON:API resource object envelope for `POST /v1/{resource}`. The named
/// fields cover every member the JSON:API spec permits in a resource object
/// (`type`, `id`, `lid`, `attributes`, `relationships`, `links`, `meta`) so a
/// well-formed client request is never wrongly flagged as malformed. Anything
/// else falls into `extras` via `#[serde(flatten)]` and is surfaced as a
/// per-key `unknown_field` validation error pointing at `/data/<key>`.
#[derive(Debug, Deserialize)]
pub(crate) struct StoreData {
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    #[serde(default)]
    pub attributes: Map<String, Value>,
    // The remaining JSON:API envelope members are accepted (so we don't flag
    // them as unknown) but not consumed by this handler yet.
    #[allow(dead_code)]
    pub id: Option<Value>,
    #[allow(dead_code)]
    pub lid: Option<Value>,
    #[allow(dead_code)]
    pub relationships: Option<Value>,
    #[allow(dead_code)]
    pub links: Option<Value>,
    #[allow(dead_code)]
    pub meta: Option<Value>,
    /// Catch-all for envelope members the JSON:API spec doesn't define. The
    /// service emits an `unknown_field` error for each entry.
    #[serde(flatten)]
    pub extras: Map<String, Value>,
}

impl Validate for StoreRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

/// `POST /v1/{resource}` — create a single record. The body is parsed as a
/// JSON:API document, projected to the caller-allowed fields, validated against
/// each field's declared `field_type`, `required`, and `enum_values`, then
/// inserted. Returns the freshly-created resource object with status 201.
pub(crate) async fn store(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    match scope
        .run(state.records().create(
            &ctx,
            principal.as_ref(),
            body.data.type_name.as_deref(),
            &body.data.attributes,
            &body.data.extras,
        ))
        .await
    {
        Ok(MutationResult { data }) => Document::new(data).into_response_with(StatusCode::CREATED),
        Err(err) => map_error(&scope, err),
    }
}

// ---------------------------------------------------------------------------
// PUT /v1/{resource}/{id}
// ---------------------------------------------------------------------------

/// `PUT /v1/{resource}/{id}` — full replacement of a record's attributes. Runs
/// the same validation pipeline as `store` (every required field must be
/// present unless it has a default), then clobbers the row's `data` JSONB.
/// Returns the post-write resource object with status 200.
pub(crate) async fn replace(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Path((_, id)): Path<(String, Uuid)>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    match scope
        .run(state.records().replace(
            &ctx,
            principal.as_ref(),
            id,
            body.data.type_name.as_deref(),
            &body.data.attributes,
            &body.data.extras,
        ))
        .await
    {
        Ok(MutationResult { data }) => {
            scope.record_found(true);
            Document::new(data).into_response()
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&scope, err)
        }
    }
}

// ---------------------------------------------------------------------------
// PATCH /v1/{resource}/{id}
// ---------------------------------------------------------------------------

/// `PATCH /v1/{resource}/{id}` — partial update. Only the attributes supplied
/// in the body are validated and merged into the row's `data` JSONB; absent
/// fields are preserved, so the required-field check is skipped.
pub(crate) async fn update(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Path((_, id)): Path<(String, Uuid)>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    match scope
        .run(state.records().update(
            &ctx,
            principal.as_ref(),
            id,
            body.data.type_name.as_deref(),
            &body.data.attributes,
            &body.data.extras,
        ))
        .await
    {
        Ok(MutationResult { data }) => {
            scope.record_found(true);
            Document::new(data).into_response()
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&scope, err)
        }
    }
}

// ---------------------------------------------------------------------------
// DELETE /v1/{resource}/{id}
// ---------------------------------------------------------------------------

/// `DELETE /v1/{resource}/{id}` — soft-delete a record (sets `deleted_at`).
/// Responds 204 with an empty body. Rows the caller can't see (missing, already
/// deleted, or filtered out by the permission's row-filter) yield 404 — never
/// 403 — to avoid leaking row existence.
pub(crate) async fn destroy(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Path((_, id)): Path<(String, Uuid)>,
) -> Response {
    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    match scope
        .run(state.records().destroy(&ctx, principal.as_ref(), id))
        .await
    {
        Ok(()) => {
            scope.record_found(true);
            Response::builder()
                .status(StatusCode::NO_CONTENT)
                .body(axum::body::Body::empty())
                .unwrap_or_else(|_| internal_error("failed to build 204"))
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&scope, err)
        }
    }
}

// ---------------------------------------------------------------------------
// POST /v1/{resource}/import?action=<preview|import>
// ---------------------------------------------------------------------------
//
// Two actions selected via the `action` query parameter:
//
// - `preview` — synchronously analyze the uploaded CSV against the resource
//   schema (visible to the caller) and return a structured preview report.
// - `import`  — validate every row strictly (no auto-injection of any field
//   from the request principal); if every row is valid, stage the rows in
//   `csv_imports`/`csv_import_rows` and dispatch a Laravel-style job batch
//   of ≤10-row inserts. Returns `202 Accepted` with the batch id.
//
// The CSV is expected as the raw request body. Content-Type is not enforced.
//
// The `resource_context` middleware already mapped this route to
// `Action::Import` based on the matched path, so the role/permission check is
// done by the time we get here.

#[derive(Deserialize)]
pub(crate) struct ImportQuery {
    action: String,
}

pub(crate) async fn import(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Query(query): Query<ImportQuery>,
    body: Bytes,
) -> Response {
    let resource_name = ctx.resource.name.clone();

    if ctx.action != Action::Import {
        tracing::error!(
            action = ctx.action.as_str(),
            "import handler invoked with unexpected action — check middleware path override"
        );
        return internal_error("import handler invoked with the wrong action");
    }

    let action = match query.action.trim() {
        "preview" => ImportAction::Preview,
        "import" => ImportAction::Import,
        other => {
            return bad_request(
                "INVALID_ACTION",
                format!("`action` must be `preview` or `import`, got `{other}`"),
            );
        }
    };

    if body.is_empty() {
        return bad_request("MISSING_FILE", "request body must contain the CSV data");
    }

    let parsed = match parse_csv(&body[..]) {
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

    let scope = state
        .telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);

    match action {
        ImportAction::Preview => {
            let report = scope.in_scope(|| state.records().import_preview(&ctx, &parsed));
            preview_response(&resource_name, &report)
        }
        ImportAction::Import => {
            let created_by = principal.as_ref().map(|p| p.user().id);
            match scope
                .run(
                    state
                        .records()
                        .import_dispatch(&ctx, &parsed, created_by, &resource_name),
                )
                .await
            {
                Ok(dispatch) => import_accepted_response(&dispatch),
                Err(err) => map_error(&scope, err),
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ImportAction {
    Preview,
    Import,
}

// ---------------------------------------------------------------------------
// Response shaping.
// ---------------------------------------------------------------------------

/// Map a [`ServiceError`] to the JSON:API response the former `api` crate
/// produced inline for the corresponding failure, tagging the handler's
/// [`otel::Scope`] with a stable `charter.error.code` plus the
/// `exception.type`/`exception.message` pair along the way.
///
/// Three variants don't carry a single `&'static str` JSON:API code the way
/// `TypeMismatch`/`NotFound`/`EmptyCsv`/`TooManyRows` do (they wrap a
/// collection of per-field/per-row errors instead), so this picks one stable
/// code per variant for the span attribute: `BadParams` -> `"BAD_PARAMS"`,
/// `Validation` -> `"VALIDATION_FAILED"`, `RowValidation` ->
/// `"ROW_VALIDATION_FAILED"`.
fn map_error(scope: &otel::Scope, err: ServiceError) -> Response {
    match err {
        ServiceError::BadParams(errors) => {
            scope.error_code("BAD_PARAMS");
            scope.error("BadParams", "request parameters failed validation");
            ErrorDocument::from_param_errors(errors).into_response_with(StatusCode::BAD_REQUEST)
        }
        ServiceError::Validation(errors) => {
            scope.error_code("VALIDATION_FAILED");
            scope.error("Validation", "request attributes failed validation");
            errors.into_response()
        }
        ServiceError::TypeMismatch { resource } => {
            scope.error_code("TYPE_MISMATCH");
            scope.error(
                "TypeMismatch",
                "`data.type` does not match the path resource",
            );
            ErrorDocument::single(
                StatusCode::CONFLICT,
                "TYPE_MISMATCH",
                "Conflict",
                format!("`data.type` must be `{resource}`"),
            )
            .into_response_with(StatusCode::CONFLICT)
        }
        ServiceError::NotFound => {
            scope.error_code("NOT_FOUND");
            scope.error("NotFound", "record not found");
            not_found_response()
        }
        ServiceError::RowValidation(errs) => {
            scope.error_code("ROW_VALIDATION_FAILED");
            scope.error("RowValidation", "one or more CSV rows failed validation");
            validation_failed_response(&errs)
        }
        ServiceError::EmptyCsv => {
            scope.error_code("EMPTY_CSV");
            scope.error("EmptyCsv", "CSV must contain at least one data row");
            bad_request("EMPTY_CSV", "CSV must contain at least one data row")
        }
        ServiceError::TooManyRows => {
            scope.error_code("TOO_MANY_ROWS");
            scope.error("TooManyRows", "CSV exceeds maximum row count");
            ErrorDocument::single(
                StatusCode::PAYLOAD_TOO_LARGE,
                "TOO_MANY_ROWS",
                "Payload Too Large",
                "CSV exceeds maximum row count",
            )
            .into_response_with(StatusCode::PAYLOAD_TOO_LARGE)
        }
        ServiceError::Internal { detail } => {
            scope.error_code("INTERNAL_ERROR");
            scope.error("Internal", detail);
            internal_error(detail)
        }
    }
}

fn finalize(data: Value, included: Vec<Value>, meta: Option<Value>) -> Document<Value> {
    let mut doc = Document::new(data);
    if !included.is_empty() {
        doc = doc.with_included(included);
    }
    if let Some(meta) = meta {
        doc = doc.with_meta(meta);
    }
    doc
}

/// Pagination state for a JSON:API list response.
///
/// `total` is the count of rows matching the query's filters, ignoring
/// `_limit`/`_offset`, so clients can drive a paged UI from a single request.
/// `pages` is reported as at least 1 even when `total == 0` so that
/// `currentPage <= pages` always holds.
fn pagination_meta(limit: i64, offset: i64, total: i64) -> Value {
    let pages = if limit > 0 {
        ((total + limit - 1) / limit).max(1)
    } else {
        1
    };
    let current_page = if limit > 0 { offset / limit + 1 } else { 1 };
    json!({
        "limit": limit,
        "offset": offset,
        "total": total,
        "pages": pages,
        "currentPage": current_page,
    })
}

fn internal_error(detail: &'static str) -> Response {
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        "Internal Server Error",
        detail,
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}

fn not_found_response() -> Response {
    ErrorDocument::single(
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
        "Not Found",
        "record not found",
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

fn bad_request(code: &'static str, detail: impl Into<String>) -> Response {
    ErrorDocument::single(StatusCode::BAD_REQUEST, code, "Bad Request", detail)
        .into_response_with(StatusCode::BAD_REQUEST)
}

fn preview_response(resource_name: &str, report: &PreviewReport) -> Response {
    #[derive(Serialize)]
    struct PreviewMapping<'a> {
        header: &'a str,
        field: Option<&'a str>,
        field_type: Option<&'a str>,
        required: Option<bool>,
        sortable: Option<bool>,
        searchable: Option<bool>,
        unique: Option<bool>,
        display_name: Option<&'a str>,
        description: Option<&'a str>,
        content_type: Option<&'a str>,
    }

    let mapping: Vec<PreviewMapping<'_>> = report
        .mapping
        .iter()
        .map(|m| PreviewMapping {
            header: m.header.as_str(),
            field: m.field.as_ref().map(|f| f.name.as_str()),
            field_type: m.field.as_ref().map(|f| f.field_type.as_str()),
            required: m.field.as_ref().map(|f| f.required),
            sortable: m.field.as_ref().map(|f| f.sortable),
            searchable: m.field.as_ref().map(|f| f.searchable),
            unique: m.field.as_ref().map(|f| f.unique),
            display_name: m.field.as_ref().and_then(|f| f.display_name.as_deref()),
            description: m.field.as_ref().and_then(|f| f.description.as_deref()),
            content_type: m.field.as_ref().and_then(|f| f.content_type.as_deref()),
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

fn import_accepted_response(dispatch: &ImportDispatch) -> Response {
    let response = json!({
        "type": "csv_import",
        "id": dispatch.import_id,
        "attributes": {
            "batch_id": dispatch.batch_id,
            "total_rows": dispatch.total_rows,
            "batch_count": dispatch.batch_count,
            "rows_per_job": dispatch.rows_per_job,
            "status": "pending",
        },
    });

    Document::new(response).into_response_with(StatusCode::ACCEPTED)
}

fn validation_failed_response(errs: &RowErrors) -> Response {
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    let limit = row_error_limit();
    let truncated = errs.errors.len() > limit;
    let mut errors: Vec<JsonApiError> = errs
        .errors
        .iter()
        .take(limit)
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
                "{} additional errors not shown (limit {limit})",
                errs.errors.len() - limit
            ),
            source: None,
        });
    }
    ErrorDocument { errors }.into_response_with(status)
}
