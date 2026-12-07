//! The `/v1/{resource}` handlers. Each one parses the request, calls a single
//! [`ResourceService`] method, and renders the result as JSON:API.
//!
//! Mounted via [`records_router`] behind auth middleware that stashes
//! [`ResourceContext`] and [`RequestActor`].

use std::collections::HashMap;

use crate::http::{JsonApiRespond, Valid, validation_errors_response};
use axum::Extension;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use charter_csv::{PreviewReport, RowErrors, parse_csv};
use database::v1::list_query;
use database::v1::resource::{
    ImportDispatch, ListResult, MutationResult, ResourceService, ServiceError, ShowResult, WriteEnvelope,
    row_error_limit,
};
use database::v1::{Action, RequestActor, ResourceContext};
use kernel::validation::{
    Document, ErrorDocument, ErrorSource, JsonApiError, Validate, ValidationErrors, codes, map_db_failure,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// CSV import bodies hold an entire resource's rows in one request.
const IMPORT_BODY_LIMIT: usize = 25 * 1024 * 1024;

/// App state the records handlers need.
pub(crate) trait RecordsState: Clone + Send + Sync + 'static {
    /// Telemetry handle for handler spans.
    fn records_telemetry(&self) -> otel::Handle;
    /// Dynamic record data-plane service.
    fn resource_service(&self) -> ResourceService;
    /// Process-local lifecycle bus for Server-Sent Events.
    fn lifecycle_bus(&self) -> crate::services::lifecycle_bus::SharedLifecycleBus;
    /// Drop cached resource metadata after a request learns a table is gone
    /// (`42P01`), so the next lookup re-reads the registry instead of routing
    /// to a dropped relation again.
    fn forget_cached_resources(&self) {}
}

/// Relative-path `/v1` records tree for [`Router::nest_service`].
pub(crate) fn records_router<S>(state: S) -> Router
where
    S: RecordsState,
{
    Router::new()
        .route("/{resource}", get(index::<S>).post(store::<S>))
        .route(
            "/{resource}/import",
            post(import::<S>).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route(
            "/{resource}/{id}",
            get(show::<S>).put(replace::<S>).patch(update::<S>).delete(destroy::<S>),
        )
        .with_state(state)
}

/// `GET /v1/{resource}` — lists records as a JSON:API collection, honoring
/// the `?_limit/_offset/_sort/fields/field__op=value/include=` query grammar
/// and projecting attributes to the role-allowed fields.
///
/// With `Accept: text/event-stream`, the same URI opens a Server-Sent Events
/// stream: a `snapshot` event with that collection document, then lifecycle
/// notices for the resource.
async fn index<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
    headers: HeaderMap,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors).into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let wants_sse = super::records_sse::prefers_event_stream(&headers);
    // Subscribe before the snapshot read so mutations during the query still
    // reach the live half of the stream.
    let sse_rx = wants_sse.then(|| state.lifecycle_bus().subscribe());
    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    match scope
        .run(state.resource_service().index(&ctx, actor.as_ref(), &opts))
        .await
    {
        Ok(ListResult {
            data,
            included,
            limit,
            offset,
            total,
        }) => {
            scope.record_count(data.len());
            let meta = pagination_meta(limit, offset, total);
            let doc = finalize(Value::Array(data), included, Some(meta));
            if let Some(rx) = sse_rx {
                return super::records_sse::resource_sse_response(rx, &ctx, &opts, &doc, None);
            }
            doc.into_response_with(StatusCode::OK)
        }
        Err(err) => map_error(&state, &scope, err),
    }
}

/// `GET /v1/{resource}/{id}` — fetches a single record as a JSON:API
/// resource, projected to caller-allowed fields. Accepts the same
/// `?include=` grammar as `index`.
///
/// With `Accept: text/event-stream`, opens an SSE stream scoped to that id.
async fn show<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
    headers: HeaderMap,
    Path((_, id)): Path<(String, Uuid)>,
    Query(raw): Query<HashMap<String, String>>,
) -> Response {
    let opts = match list_query::parse(&raw, &ctx) {
        Ok(opts) => opts,
        Err(errors) => {
            return ErrorDocument::from_param_errors(errors).into_response_with(StatusCode::BAD_REQUEST);
        }
    };

    let wants_sse = super::records_sse::prefers_event_stream(&headers);
    let sse_rx = wants_sse.then(|| state.lifecycle_bus().subscribe());
    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    match scope
        .run(state.resource_service().show(&ctx, actor.as_ref(), &opts, id))
        .await
    {
        Ok(ShowResult { data, included }) => {
            scope.record_found(true);
            let doc = finalize(data, included, None);
            if let Some(rx) = sse_rx {
                return super::records_sse::resource_sse_response(rx, &ctx, &opts, &doc, Some(id));
            }
            doc.into_response_with(StatusCode::OK)
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&state, &scope, err)
        }
    }
}

/// Request body for `POST /v1/{resource}`. Validation is a no-op here — the
/// real checks need the per-request `ResourceContext` and run in the service.
#[derive(Debug, Deserialize)]
struct StoreRequest {
    pub data: StoreData,
}

/// JSON:API resource object envelope for `POST /v1/{resource}`. Named fields
/// cover every member the spec permits in a resource object; anything else
/// falls into `extras` via `#[serde(flatten)]` and surfaces as a per-key
/// `unknown_field` error pointing at `/data/<key>`.
#[derive(Debug, Deserialize)]
struct StoreData {
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    #[serde(default)]
    pub attributes: Map<String, Value>,
    /// Charter assigns record ids, so a client-chosen `id`/`lid` on `POST` is
    /// refused rather than ignored (JSON:API's 403 for an unsupported
    /// client-generated id).
    pub id: Option<Value>,
    pub lid: Option<Value>,
    pub relationships: Option<Value>,
    /// Accepted and ignored: the server builds its own `links`/`meta`.
    #[serde(rename = "links")]
    pub _links: Option<Value>,
    #[serde(rename = "meta")]
    pub _meta: Option<Value>,
    /// Catch-all for undefined envelope members; each surfaces as an
    /// `unknown_field` error.
    #[serde(flatten)]
    pub extras: Map<String, Value>,
}

impl Validate for StoreRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = kernel::validation::Validator::new();
        if let Some(rel) = &self.data.relationships
            && !rel.is_null()
            && rel.as_object().is_none_or(|o| !o.is_empty())
        {
            v.push(
                "/data/relationships",
                "unsupported",
                "write `relationships` is not supported; send relation ids as attributes",
            );
        }
        v.finish()
    }
}

/// `POST /v1/{resource}` — creates a record: parses a JSON:API body,
/// validates against each field's type/required/enum rules, then inserts.
/// Returns the created resource with status 201.
async fn store<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    if let Some(member) = client_generated_id(&body.data) {
        scope.error_code(codes::CLIENT_GENERATED_ID_UNSUPPORTED);
        scope.error(
            codes::CLIENT_GENERATED_ID_UNSUPPORTED,
            "the client supplied its own record id",
        );
        return client_generated_id_response(member);
    }
    let envelope = WriteEnvelope {
        type_name: body.data.type_name,
        attributes: body.data.attributes,
        envelope_extras: body.data.extras,
    };
    match scope
        .run(state.resource_service().create(&ctx, actor.as_ref(), envelope))
        .await
    {
        Ok(MutationResult { data }) => Document::new(data).into_response_with(StatusCode::CREATED),
        Err(err) => map_error(&state, &scope, err),
    }
}

/// `"id"` or `"lid"` when the body supplies one, so `store` can name the
/// offending member in the response pointer. A JSON `null` doesn't count.
fn client_generated_id(data: &StoreData) -> Option<&'static str> {
    let present = |member: &Option<Value>| member.as_ref().is_some_and(|v| !v.is_null());
    if present(&data.id) {
        Some("id")
    } else if present(&data.lid) {
        Some("lid")
    } else {
        None
    }
}

fn client_generated_id_response(member: &'static str) -> Response {
    let status = StatusCode::FORBIDDEN;
    ErrorDocument {
        errors: vec![JsonApiError {
            status: status.as_u16().to_string(),
            code: codes::CLIENT_GENERATED_ID_UNSUPPORTED,
            title: "Forbidden",
            detail: format!("`data.{member}` is not supported; Charter assigns record ids"),
            source: Some(ErrorSource {
                pointer: Some(format!("/data/{member}")),
                parameter: None,
            }),
        }],
    }
    .into_response_with(status)
}

/// `PUT /v1/{resource}/{id}` — full replacement of a record's attributes,
/// same validation pipeline as `store`. Returns the updated resource with
/// status 200.
async fn replace<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
    Path((_, id)): Path<(String, Uuid)>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    let envelope = WriteEnvelope {
        type_name: body.data.type_name,
        attributes: body.data.attributes,
        envelope_extras: body.data.extras,
    };
    match scope
        .run(state.resource_service().replace(&ctx, actor.as_ref(), id, envelope))
        .await
    {
        Ok(MutationResult { data }) => {
            scope.record_found(true);
            Document::new(data).into_response_with(StatusCode::OK)
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&state, &scope, err)
        }
    }
}

/// `PATCH /v1/{resource}/{id}` — partial update; only supplied attributes
/// are validated and merged, so the required-field check is skipped.
async fn update<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
    Path((_, id)): Path<(String, Uuid)>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    let envelope = WriteEnvelope {
        type_name: body.data.type_name,
        attributes: body.data.attributes,
        envelope_extras: body.data.extras,
    };
    match scope
        .run(state.resource_service().update(&ctx, actor.as_ref(), id, envelope))
        .await
    {
        Ok(MutationResult { data }) => {
            scope.record_found(true);
            Document::new(data).into_response_with(StatusCode::OK)
        }
        Err(err) => {
            if matches!(err, ServiceError::NotFound) {
                scope.record_found(false);
            }
            map_error(&state, &scope, err)
        }
    }
}

/// `DELETE /v1/{resource}/{id}` — soft-deletes a record (sets `deleted_at`),
/// responding 204. Rows the caller can't see yield 404, never 403, to avoid
/// leaking row existence.
async fn destroy<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
    Path((_, id)): Path<(String, Uuid)>,
) -> Response {
    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);
    scope.has_record_id(true);
    match scope
        .run(state.resource_service().destroy(&ctx, actor.as_ref(), id))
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
            map_error(&state, &scope, err)
        }
    }
}

#[derive(Deserialize)]
struct ImportQuery {
    action: Option<String>,
}

/// `POST /v1/{resource}/import?action=<preview|import>`. `preview` reports how
/// the CSV would land; `import` stages every row and queues a job, returning
/// 202 with the batch id, or rejects the whole file if any row fails.
///
/// Permission was already checked by the `resource_context` middleware.
async fn import<S: RecordsState>(
    State(state): State<S>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(RequestActor(actor)): Extension<RequestActor>,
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

    let action = match parse_import_action(query.action.as_deref()) {
        Ok(action) => action,
        Err(detail) => return bad_request(codes::INVALID_ACTION, detail),
    };

    if body.is_empty() {
        return bad_request(codes::MISSING_FILE, "request body must contain the CSV data");
    }

    // CSV parsing is CPU-bound and non-yielding; run it on the blocking
    // thread pool rather than the async request thread.
    let parsed = match tokio::task::spawn_blocking(move || parse_csv(&body[..])).await {
        Ok(Ok(parsed)) => parsed,
        Ok(Err(err)) => {
            return ErrorDocument::single(
                StatusCode::BAD_REQUEST.as_u16(),
                codes::INVALID_CSV,
                "Bad Request",
                err.to_string(),
            )
            .into_response_with(StatusCode::BAD_REQUEST);
        }
        Err(join_err) => {
            tracing::error!(error = %join_err, "CSV parse task failed to complete");
            return internal_error("failed to parse the uploaded CSV");
        }
    };

    let scope = state
        .records_telemetry()
        .resource_span(ctx.action.as_str(), &ctx.resource.name);

    match action {
        ImportAction::Preview => {
            // Strict schema-vs-header validation, also CPU-bound; keep it off
            // the async thread the same way.
            let service = state.resource_service();
            let preview_scope = scope.clone();
            let report = match tokio::task::spawn_blocking(move || {
                preview_scope.in_scope(|| service.import_preview(&ctx, &parsed))
            })
            .await
            {
                Ok(report) => report,
                Err(join_err) => {
                    tracing::error!(error = %join_err, "CSV preview task failed to complete");
                    return internal_error("failed to preview the uploaded CSV");
                }
            };
            preview_response(&resource_name, &report)
        }
        ImportAction::Import => {
            // `None` for an anonymous caller, so the import is attributed to
            // nobody rather than to a stand-in.
            let created_by = actor.as_ref().map(|a| a.user_id);
            match scope
                .run(state.resource_service().import_dispatch(
                    &ctx,
                    actor.as_ref(),
                    &parsed,
                    created_by,
                    &resource_name,
                ))
                .await
            {
                Ok(dispatch) => import_accepted_response(&dispatch),
                Err(err) => map_error(&state, &scope, err),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportAction {
    Preview,
    Import,
}

/// Maps the raw `?action=` value to an [`ImportAction`], or the detail
/// message for the caller's `invalid_action` 400 response when it's
/// missing, blank, or unrecognized.
fn parse_import_action(raw: Option<&str>) -> Result<ImportAction, String> {
    match raw.unwrap_or("").trim() {
        "preview" => Ok(ImportAction::Preview),
        "import" => Ok(ImportAction::Import),
        "" => Err("`action` query parameter is required and must be `preview` or `import`".to_owned()),
        other => Err(format!("`action` must be `preview` or `import`, got `{other}`")),
    }
}

/// Maps a [`ServiceError`] to its JSON:API response, tagging the handler's
/// [`otel::Scope`] with the same `charter.error.code` the body's first error
/// object carries — a dashboard filtered on one must find the other.
fn map_error<S: RecordsState>(state: &S, scope: &otel::Scope, err: ServiceError) -> Response {
    match err {
        ServiceError::BadParams(errors) => {
            tag(scope, first_param_code(&errors), "request parameters failed validation");
            ErrorDocument::from_param_errors(errors).into_response_with(StatusCode::BAD_REQUEST)
        }
        ServiceError::Validation(errors) => {
            tag(
                scope,
                first_field_code(&errors.errors),
                "request attributes failed validation",
            );
            for err in &errors.errors {
                tracing::info!(
                    field = err.field.as_str(),
                    code = err.code,
                    "charter.validation.failure"
                );
            }
            validation_errors_response(errors)
        }
        ServiceError::TypeMismatch { resource } => {
            tag(
                scope,
                codes::TYPE_MISMATCH,
                "`data.type` does not match the path resource",
            );
            ErrorDocument::single(
                StatusCode::CONFLICT.as_u16(),
                codes::TYPE_MISMATCH,
                "Conflict",
                format!("`data.type` must be `{resource}`"),
            )
            .into_response_with(StatusCode::CONFLICT)
        }
        ServiceError::Forbidden { detail } => {
            tag(scope, codes::FORBIDDEN, detail);
            ErrorDocument::single(StatusCode::FORBIDDEN.as_u16(), codes::FORBIDDEN, "Forbidden", detail)
                .into_response_with(StatusCode::FORBIDDEN)
        }
        ServiceError::DeleteRestricted {
            parent_resource,
            child_resource,
            child_field,
        } => {
            let detail = format!(
                "cannot delete `{parent_resource}` while `{child_resource}` rows reference it via `{child_field}`"
            );
            tag(scope, codes::BOUND, &detail);
            ErrorDocument::single(StatusCode::CONFLICT.as_u16(), codes::BOUND, "Conflict", detail)
                .into_response_with(StatusCode::CONFLICT)
        }
        ServiceError::CascadeLimit { limit } => {
            let detail = format!("delete cascade would soft-delete more than {limit} related rows");
            tag(scope, codes::CONFLICT, &detail);
            ErrorDocument::single(StatusCode::CONFLICT.as_u16(), codes::CONFLICT, "Conflict", detail)
                .into_response_with(StatusCode::CONFLICT)
        }
        ServiceError::NotFound => {
            tag(scope, codes::NOT_FOUND, "record not found");
            not_found_response()
        }
        ServiceError::ResourceMissing { resource } => {
            // Drop stale cache entries so the next request re-reads the registry
            // instead of querying the missing table again within the TTL.
            state.forget_cached_resources();
            let detail = format!("resource `{resource}` does not exist");
            tag(scope, codes::NOT_FOUND, &detail);
            ErrorDocument::single(StatusCode::NOT_FOUND.as_u16(), codes::NOT_FOUND, "Not Found", detail)
                .into_response_with(StatusCode::NOT_FOUND)
        }
        ServiceError::RowValidation(errs) => {
            tag(scope, first_row_code(&errs), "one or more CSV rows failed validation");
            validation_failed_response(&errs)
        }
        ServiceError::EmptyCsv => {
            tag(scope, codes::EMPTY_CSV, "CSV must contain at least one data row");
            bad_request(codes::EMPTY_CSV, "CSV must contain at least one data row")
        }
        ServiceError::TooManyRows => {
            tag(scope, codes::TOO_MANY_ROWS, "CSV exceeds maximum row count");
            ErrorDocument::single(
                StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                codes::TOO_MANY_ROWS,
                "Payload Too Large",
                "CSV exceeds maximum row count",
            )
            .into_response_with(StatusCode::PAYLOAD_TOO_LARGE)
        }
        ServiceError::Db(failure) => {
            let (code, error) = map_db_failure(&failure.as_borrowed());
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            tag(scope, error.code, &error.detail);
            ErrorDocument { errors: vec![error] }.into_response_with(status)
        }
        ServiceError::Internal { detail } => {
            tag(scope, codes::INTERNAL_ERROR, detail);
            internal_error(detail)
        }
    }
}

/// Stamp the span with the wire code, used as both the error code and the
/// `exception.type` so the two can't drift.
fn tag(scope: &otel::Scope, code: &'static str, message: &str) {
    scope.error_code(code);
    scope.error(code, message);
}

fn first_param_code(errors: &[kernel::validation::ParamError]) -> &'static str {
    errors.first().map_or(codes::BAD_REQUEST, |e| e.code)
}

fn first_field_code(errors: &[kernel::validation::FieldError]) -> &'static str {
    errors.first().map_or(codes::VALIDATION_ERROR, |e| e.code)
}

fn first_row_code(errs: &RowErrors) -> &'static str {
    errs.errors.first().map_or(codes::VALIDATION_ERROR, |e| e.code)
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

/// Pagination metadata for a JSON:API list response. `total` ignores
/// `_limit`/`_offset`. `pages` is reported as at least 1 even when
/// `total == 0` so `currentPage <= pages` always holds.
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
        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
        codes::INTERNAL_ERROR,
        "Internal Server Error",
        detail,
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}

fn not_found_response() -> Response {
    ErrorDocument::single(
        StatusCode::NOT_FOUND.as_u16(),
        codes::NOT_FOUND,
        "Not Found",
        "record not found",
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

fn bad_request(code: &'static str, detail: impl Into<String>) -> Response {
    ErrorDocument::single(StatusCode::BAD_REQUEST.as_u16(), code, "Bad Request", detail)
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

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::{Request, header};
    use serde_json::json;

    use super::*;
    use crate::testing::from_response;

    fn json_request(body: &'static str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/v1/properties")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    }

    /// Unwrap the rejection out of a `Valid<StoreRequest>::from_request`
    /// result; `Valid<T>` doesn't derive `Debug`, so `unwrap_err` isn't
    /// available directly.
    fn expect_rejection(result: Result<Valid<StoreRequest>, Response>) -> Response {
        match result {
            Ok(_) => panic!("expected the request to be rejected"),
            Err(response) => response,
        }
    }

    #[tokio::test]
    async fn missing_data_member_is_missing_field_at_data_pointer() {
        let req = json_request("{}");
        let err = expect_rejection(Valid::<StoreRequest>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_unprocessable()
            .assert_json(json!({
                "errors": [{
                    "code": "missing_field",
                    "source": { "pointer": "/data" }
                }]
            }));
    }

    #[tokio::test]
    async fn wrong_type_on_data_is_invalid_type_at_data_pointer() {
        let req = json_request(r#"{"data": 5}"#);
        let err = expect_rejection(Valid::<StoreRequest>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_unprocessable()
            .assert_json(json!({
                "errors": [{
                    "code": "invalid_type",
                    "source": { "pointer": "/data" }
                }]
            }));
    }

    #[tokio::test]
    async fn wrong_type_on_nested_attributes_is_invalid_type_at_nested_pointer() {
        let req = json_request(r#"{"data":{"attributes":5}}"#);
        let err = expect_rejection(Valid::<StoreRequest>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_unprocessable()
            .assert_json(json!({
                "errors": [{
                    "code": "invalid_type",
                    "source": { "pointer": "/data/attributes" }
                }]
            }));
    }

    #[tokio::test]
    async fn malformed_json_stays_400_with_no_pointer() {
        let req = json_request("{not json");
        let err = expect_rejection(Valid::<StoreRequest>::from_request(req, &()).await);
        from_response(err)
            .await
            .unwrap()
            .assert_bad_request()
            .assert_error_code("invalid_json")
            .assert_json_missing_path("errors.0.source");
    }

    #[tokio::test]
    async fn standard_jsonapi_envelope_members_are_tolerated() {
        let req = json_request(
            r#"{"data":{"type":"properties","id":"x","lid":"y","relationships":{},"links":{},"meta":{},"attributes":{}}}"#,
        );
        let Valid(body) = Valid::<StoreRequest>::from_request(req, &())
            .await
            .expect("standard envelope members must parse");
        assert_eq!(body.data.type_name.as_deref(), Some("properties"));
        assert_eq!(
            body.data.extras.len(),
            0,
            "standard members must not land in extras: {:?}",
            body.data.extras
        );
    }

    #[tokio::test]
    async fn unknown_envelope_keys_land_in_extras() {
        let req = json_request(r#"{"data":{"attributes":{},"bogus":1}}"#);
        let Valid(body) = Valid::<StoreRequest>::from_request(req, &())
            .await
            .expect("unknown keys are parsed, not rejected, at the extractor layer");
        assert_eq!(body.data.extras.get("bogus"), Some(&json!(1)));
    }

    #[test]
    fn recognizes_preview_and_import() {
        assert_eq!(parse_import_action(Some("preview")), Ok(ImportAction::Preview));
        assert_eq!(parse_import_action(Some("import")), Ok(ImportAction::Import));
    }

    #[test]
    fn trims_surrounding_whitespace() {
        assert_eq!(parse_import_action(Some("  preview  ")), Ok(ImportAction::Preview));
    }

    #[test]
    fn blank_action_is_treated_as_missing() {
        let missing = parse_import_action(None).expect_err("missing action must be rejected");
        let blank = parse_import_action(Some("   ")).expect_err("blank action must be rejected");
        assert_eq!(
            missing, blank,
            "a blank `?action=` should read identically to an absent one"
        );
        assert!(
            missing.contains("required"),
            "detail should say `action` is required, not merely unrecognized: {missing}"
        );
    }

    #[test]
    fn unrecognized_action_names_the_bad_value() {
        let detail = parse_import_action(Some("frobnicate")).expect_err("unrecognized action must be rejected");
        assert!(
            detail.contains("frobnicate"),
            "detail should name the unrecognized value: {detail}"
        );
    }

    /// Exercises the same `parse_import_action` -> `bad_request` composition
    /// the handler uses, so the JSON:API shape for a missing `?action=` is
    /// covered end-to-end (this is the case that previously never reached
    /// the handler at all, back when `action` was a required `String`).
    #[tokio::test]
    async fn missing_action_is_a_json_api_bad_request() {
        let detail = parse_import_action(None).expect_err("missing action must be rejected");
        let response = bad_request(codes::INVALID_ACTION, detail);
        from_response(response)
            .await
            .unwrap()
            .assert_bad_request()
            .assert_error_code(codes::INVALID_ACTION)
            .assert_json_path("errors.0.status", "400")
            .assert_json_path("errors.0.title", "Bad Request")
            .assert_json_path_where("errors.0.detail", |detail: String| detail.contains("required"));
    }

    #[derive(Clone)]
    struct StubRecordsState {
        forgotten: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl RecordsState for StubRecordsState {
        fn records_telemetry(&self) -> otel::Handle {
            otel::noop()
        }

        fn resource_service(&self) -> ResourceService {
            panic!("stub does not serve records")
        }

        fn lifecycle_bus(&self) -> crate::services::lifecycle_bus::SharedLifecycleBus {
            panic!("stub does not serve SSE")
        }

        fn forget_cached_resources(&self) {
            self.forgotten.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn dropped_table_is_resource_not_found_and_forgets_cache() {
        let forgotten = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let state = StubRecordsState {
            forgotten: std::sync::Arc::clone(&forgotten),
        };
        let scope = state.records_telemetry().resource_span("read", "lists");
        let response = map_error(
            &state,
            &scope,
            ServiceError::ResourceMissing {
                resource: "lists".to_owned(),
            },
        );
        from_response(response)
            .await
            .unwrap()
            .assert_not_found()
            .assert_error_code(codes::NOT_FOUND)
            .assert_json_path("errors.0.detail", "resource `lists` does not exist");
        assert!(
            forgotten.load(std::sync::atomic::Ordering::SeqCst),
            "a dropped table must clear the resource cache"
        );
    }
}
