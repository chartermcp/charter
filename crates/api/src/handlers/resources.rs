use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use auth::Principal;
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use csv_import::{ImportBatchJob, PreviewReport, RowErrors, parse_csv, preview, validate_rows};
use db::{
    AppendRecord, CreateCsvImport, CreateCsvImportRow, CsvImportRows, CsvImports, Database, Entity,
    FieldRow, Fields, FieldsFilter, Record,
};
use queue::QueueExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;
use validation::rules::{self, max_length, one_of, required_str};
use validation::{
    Document, ErrorDocument, ErrorSource, JsonApiError, Valid, Validate, ValidationErrors,
    Validator,
};

use crate::AppState;
use crate::context::{Action, ResourceContext};
use crate::handlers::list_query::{self, ListOptions};
use crate::handlers::middleware::MiddlewarePrincipal;
use crate::handlers::read_helpers::to_resource_object;
use crate::handlers::sideload::{self, Sideload, SideloadError};

const STRING_MAX: usize = 255;
const TEXT_MAX: usize = 65_536;

/// Soft cap on per-row validation errors surfaced in the 422 response, so a
/// garbage CSV doesn't produce a megabyte JSON body.
const ROW_ERROR_LIMIT: usize = 100;

/// One job ↔ this many CSV rows. Plan-spec value; if you change it, update
/// the docs in both the handler and `ImportBatchJob` together.
const ROWS_PER_JOB: usize = 10;

/// `GET /v1/{resource}` — list records in `resource`'s table as a JSON:API
/// collection, honoring the documented
/// `?_limit / _offset / _sort / fields / field__op=value / include=path[,…]`
/// grammar and projecting attributes to the role-allowed fields (and, if
/// the request narrows it further via `?fields=`, to that intersection).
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

    let resource_name = ctx.resource.name.as_str();
    let attribute_fields = select_attribute_fields(&ctx.allowed_fields, opts.select.as_deref());

    let db_opts = opts.to_db();
    let rows = match state.db.list(resource_name, &db_opts).await {
        Ok(r) => r,
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "list failed");
            return internal_error("failed to list records");
        }
    };
    let total = match state.db.count(resource_name, Some(&db_opts)).await {
        Ok(n) => n,
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "count failed");
            return internal_error("failed to count records");
        }
    };

    let sideload = match resolve_includes(&state, &ctx, &opts, &rows).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let data: Vec<Value> = rows
        .into_iter()
        .map(|r| build_object(resource_name, r, &attribute_fields, &sideload.by_parent))
        .collect();
    let meta = pagination_meta(opts.limit, opts.offset, total);
    finalize(Value::Array(data), sideload.included, Some(meta)).into_response()
}

/// `GET /v1/{resource}/{id}` — fetch a single record as a JSON:API resource,
/// projected to the caller-allowed fields. Accepts the same `?include=`
/// grammar as `index`; other query params (sort, limit, etc.) are parsed
/// for envelope consistency but have no effect on a single-row read.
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

    let resource_name = ctx.resource.name.as_str();
    let row = match state.db.get(resource_name, id).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            return ErrorDocument::single(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "Not Found",
                "record not found",
            )
            .into_response_with(StatusCode::NOT_FOUND);
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, id = %id, "get failed");
            return internal_error("failed to get record");
        }
    };

    let sideload = match resolve_includes(&state, &ctx, &opts, std::slice::from_ref(&row)).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let data = build_object(resource_name, row, &ctx.allowed_fields, &sideload.by_parent);
    finalize(data, sideload.included, None).into_response()
}

async fn resolve_includes(
    state: &AppState,
    ctx: &ResourceContext,
    opts: &ListOptions,
    rows: &[Record],
) -> Result<Sideload, Response> {
    if opts.include.is_empty() {
        return Ok(Sideload {
            by_parent: HashMap::new(),
            included: Vec::new(),
        });
    }
    // We deliberately call the resolver even when `rows` is empty so that
    // include-permission validation runs and an unreadable include target
    // yields a 400 rather than slipping through as a silent 200 [].
    match sideload::resolve(state, ctx, rows, &opts.include, &ctx.role).await {
        Ok(s) => Ok(s),
        Err(SideloadError::BadRequest(errors)) => {
            Err(ErrorDocument::from_param_errors(errors)
                .into_response_with(StatusCode::BAD_REQUEST))
        }
        Err(SideloadError::Internal(detail)) => {
            tracing::error!(detail = %detail, "include resolve failed");
            Err(internal_error("failed to resolve includes"))
        }
    }
}

fn build_object(
    resource_name: &str,
    record: Record,
    attribute_fields: &[FieldRow],
    by_parent: &HashMap<Uuid, Map<String, Value>>,
) -> Value {
    let id = record.id;
    let mut obj = to_resource_object(resource_name, record, attribute_fields);
    if let Some(rels) = by_parent.get(&id)
        && let Value::Object(map) = &mut obj
    {
        map.insert("relationships".to_owned(), Value::Object(rels.clone()));
    }
    obj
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

/// Narrow `allowed_fields` to those explicitly requested via `?fields=...`,
/// preserving the order from the registry (not the request). When no
/// `fields` param was given, the full allowed set is returned.
fn select_attribute_fields(allowed: &[FieldRow], requested: Option<&[String]>) -> Vec<FieldRow> {
    let Some(requested) = requested else {
        return allowed.to_vec();
    };
    let want: HashSet<&str> = requested.iter().map(String::as_str).collect();
    allowed
        .iter()
        .filter(|f| want.contains(f.name.as_str()))
        .cloned()
        .collect()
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
/// enum membership) depend on the per-request `ResourceContext` and are run
/// in the handler.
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
    /// handler emits an `unknown_field` error for each entry.
    #[serde(flatten)]
    pub extras: Map<String, Value>,
}

impl Validate for StoreRequest {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

/// The acting-user subject for an audit entry. Callers `.map` this over the
/// optional principal — a `None` principal (a resource that opts into
/// `allow_anonymous_access`) records no subject.
fn user_subject(principal: &Principal) -> Entity {
    let user = principal.user();
    Entity {
        kind: "user".to_owned(),
        id: user.id.to_string(),
        label: Some(user.name.clone()),
    }
}

/// Append a best-effort audit record for a record mutation. A ledger failure is
/// logged and swallowed — it must never turn a successful write into an error.
async fn audit(
    state: &AppState,
    action: String,
    subject: Option<Entity>,
    object: Entity,
    data: Value,
) {
    if let Err(err) = state
        .ledger
        .append(AppendRecord {
            action,
            subject,
            object: Some(object),
            data: Some(data),
            ..Default::default()
        })
        .await
    {
        tracing::warn!(error = %err, "ledger append failed");
    }
}

/// `POST /v1/{resource}` — create a single record. The body is parsed as a
/// JSON:API document, projected to the caller-allowed fields, validated
/// against each field's declared `field_type`, `required`, and `enum_values`,
/// then inserted via the shared `Client`. Returns the freshly-created
/// resource object with status 201.
pub(crate) async fn store(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();

    if let Some(type_name) = body.data.type_name.as_deref() {
        if type_name != resource_name {
            return ErrorDocument::single(
                StatusCode::CONFLICT,
                "TYPE_MISMATCH",
                "Conflict",
                format!("`data.type` must be `{resource_name}`"),
            )
            .into_response_with(StatusCode::CONFLICT);
        }
    }

    let attributes = match project_and_validate(
        &body.data.attributes,
        &body.data.extras,
        &ctx.allowed_fields,
    ) {
        Ok(attrs) => attrs,
        Err(errors) => return errors.into_response(),
    };

    match state
        .db
        .insert(resource_name, &Value::Object(attributes))
        .await
    {
        Ok(record) => {
            audit(
                &state,
                format!("{resource_name}.created"),
                principal.as_ref().map(user_subject),
                Entity {
                    kind: resource_name.to_owned(),
                    id: record.id.to_string(),
                    label: None,
                },
                json!({ "after": record.data.clone() }),
            )
            .await;
            let data = to_resource_object(resource_name, record, &ctx.allowed_fields);
            Document::new(data).into_response_with(StatusCode::CREATED)
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "insert failed");
            internal_error("failed to create record")
        }
    }
}

/// `PUT /v1/{resource}/{id}` — full replacement of a record's attributes.
/// Runs the same validation pipeline as `store` (every required field must
/// be present unless it has a default), then writes via `Client::update`
/// which clobbers the row's `data` JSONB. Returns the post-write resource
/// object with status 200.
pub(crate) async fn replace(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Path((_, id)): Path<(String, Uuid)>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();

    if let Some(resp) = check_type(body.data.type_name.as_deref(), resource_name) {
        return resp;
    }

    // Load the existing row so the row-ownership filter can be evaluated
    // *before* spending validation cycles on the body.
    let existing = match load_writable_row(&state, &ctx, principal.as_ref(), id).await {
        Ok(record) => record,
        Err(resp) => return resp,
    };

    let attributes = match project_and_validate(
        &body.data.attributes,
        &body.data.extras,
        &ctx.allowed_fields,
    ) {
        Ok(attrs) => attrs,
        Err(errors) => return errors.into_response(),
    };

    match state
        .db
        .update(resource_name, existing.id, &Value::Object(attributes))
        .await
    {
        Ok(Some(record)) => {
            audit(
                &state,
                format!("{resource_name}.replaced"),
                principal.as_ref().map(user_subject),
                Entity {
                    kind: resource_name.to_owned(),
                    id: record.id.to_string(),
                    label: None,
                },
                json!({ "before": existing.data, "after": record.data.clone() }),
            )
            .await;
            updated_response(resource_name, record, &ctx.allowed_fields)
        }
        Ok(None) => not_found_response(),
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, %id, "replace failed");
            internal_error("failed to replace record")
        }
    }
}

/// `PATCH /v1/{resource}/{id}` — partial update. Only the attributes
/// supplied in the body are validated and merged into the row's `data`
/// JSONB via `Client::patch` (the SQL `||` operator); absent fields are
/// preserved, so the required-field check is skipped.
pub(crate) async fn update(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Path((_, id)): Path<(String, Uuid)>,
    Valid(body): Valid<StoreRequest>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();

    if let Some(resp) = check_type(body.data.type_name.as_deref(), resource_name) {
        return resp;
    }

    let existing = match load_writable_row(&state, &ctx, principal.as_ref(), id).await {
        Ok(record) => record,
        Err(resp) => return resp,
    };

    let attributes = match project_partial(
        &body.data.attributes,
        &body.data.extras,
        &ctx.allowed_fields,
    ) {
        Ok(attrs) => attrs,
        Err(errors) => return errors.into_response(),
    };

    // PATCH = shallow-merge the partial over the existing row's data (top-level
    // keys overwrite, identical to the old jsonb `||`), then replace wholesale.
    // `existing` is already loaded above, so this adds no extra round-trip.
    let mut merged = if let Value::Object(map) = existing.data.clone() {
        map
    } else {
        Map::new()
    };
    merged.extend(attributes);
    match state
        .db
        .update(resource_name, existing.id, &Value::Object(merged))
        .await
    {
        Ok(Some(record)) => {
            audit(
                &state,
                format!("{resource_name}.updated"),
                principal.as_ref().map(user_subject),
                Entity {
                    kind: resource_name.to_owned(),
                    id: record.id.to_string(),
                    label: None,
                },
                json!({ "before": existing.data, "after": record.data.clone() }),
            )
            .await;
            updated_response(resource_name, record, &ctx.allowed_fields)
        }
        Ok(None) => not_found_response(),
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, %id, "patch failed");
            internal_error("failed to update record")
        }
    }
}

/// `DELETE /v1/{resource}/{id}` — soft-delete a record (sets `deleted_at`).
/// Responds 204 with an empty body. Rows the caller can't see (missing,
/// already deleted, or filtered out by the permission's row-filter) yield
/// 404 — never 403 — to avoid leaking row existence.
pub(crate) async fn destroy(
    State(state): State<AppState>,
    Extension(ctx): Extension<ResourceContext>,
    Extension(MiddlewarePrincipal(principal)): Extension<MiddlewarePrincipal>,
    Path((_, id)): Path<(String, Uuid)>,
) -> Response {
    let resource_name = ctx.resource.name.as_str();

    let existing = match load_writable_row(&state, &ctx, principal.as_ref(), id).await {
        Ok(record) => record,
        Err(resp) => return resp,
    };

    match state.db.delete(resource_name, existing.id).await {
        Ok(true) => {
            audit(
                &state,
                format!("{resource_name}.deleted"),
                principal.as_ref().map(user_subject),
                Entity {
                    kind: resource_name.to_owned(),
                    id: existing.id.to_string(),
                    label: None,
                },
                json!({ "before": existing.data }),
            )
            .await;
            Response::builder()
                .status(StatusCode::NO_CONTENT)
                .body(axum::body::Body::empty())
                .unwrap_or_else(|_| internal_error("failed to build 204"))
        }
        // A `false` here means another request slipped in between the load
        // and the delete; treat it the same as a fresh 404 so the caller
        // doesn't have to differentiate.
        Ok(false) => not_found_response(),
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, %id, "delete failed");
            internal_error("failed to delete record")
        }
    }
}

/// Type-check the `data.type` envelope against the path resource name and
/// produce a 409 response if they disagree. `None` means the client omitted
/// `type`, which is permitted (matches the POST behavior).
fn check_type(type_name: Option<&str>, resource_name: &str) -> Option<Response> {
    let name = type_name?;
    if name == resource_name {
        return None;
    }
    Some(
        ErrorDocument::single(
            StatusCode::CONFLICT,
            "TYPE_MISMATCH",
            "Conflict",
            format!("`data.type` must be `{resource_name}`"),
        )
        .into_response_with(StatusCode::CONFLICT),
    )
}

/// Load the row by id, then evaluate the permission's row-level `filters`
/// against it (e.g. "agent can only update properties where `listed_by` ==
/// `principal.id`"). Returns the row on success, or a ready-to-send response
/// on missing / not-owned. Both rejection cases use 404 so a caller can't
/// probe which ids exist outside their scope.
async fn load_writable_row(
    state: &AppState,
    ctx: &ResourceContext,
    principal: Option<&Principal>,
    id: Uuid,
) -> Result<Record, Response> {
    let resource_name = ctx.resource.name.as_str();
    let row = match state.db.get(resource_name, id).await {
        Ok(Some(row)) => row,
        Ok(None) => return Err(not_found_response()),
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, %id, "load failed");
            return Err(internal_error("failed to load record"));
        }
    };
    if !row_matches_filters(&row, ctx.filters.as_ref(), principal) {
        // Deliberately a 404 (not 403): exposing "exists but you can't touch
        // it" is an information leak. Audit logs still capture the role and
        // principal upstream of this point.
        tracing::debug!(
            resource = %resource_name,
            %id,
            role = %ctx.role,
            "row-filter rejected write",
        );
        return Err(not_found_response());
    }
    Ok(row)
}

/// Evaluate the JSONB `filters` array from a permission row against a
/// fetched record. `None` filters (no row-level constraint configured) is
/// always a match. Each filter is `{field, operator, claim}`; today we only
/// support `operator: eq` and `claim: id`, which covers the
/// "row-belongs-to-caller" pattern. Unknown operators or claims fail closed.
fn row_matches_filters(
    record: &Record,
    filters: Option<&Value>,
    principal: Option<&Principal>,
) -> bool {
    let Some(filter_array) = filters.and_then(Value::as_array) else {
        return true;
    };
    if filter_array.is_empty() {
        return true;
    }
    for filter in filter_array {
        let Some(obj) = filter.as_object() else {
            tracing::warn!(?filter, "permission filter is not an object — rejecting");
            return false;
        };
        let field = obj.get("field").and_then(Value::as_str).unwrap_or("");
        let operator = obj.get("operator").and_then(Value::as_str).unwrap_or("eq");
        let claim = obj.get("claim").and_then(Value::as_str);
        let expected = claim.and_then(|c| resolve_claim(c, principal));
        let actual = record.data.get(field);
        if !filter_op_matches(operator, actual, expected.as_ref()) {
            return false;
        }
    }
    true
}

/// Resolve a `claim:` reference to a concrete `serde_json::Value` from the
/// authenticated principal. Today only `id` is supported (the user's UUID
/// rendered as a string, matching how relation fields are stored). New
/// claims should be added here as the registry grows.
fn resolve_claim(claim: &str, principal: Option<&Principal>) -> Option<Value> {
    let principal = principal?;
    if claim == "id" {
        return Some(Value::String(principal.user().id.to_string()));
    }
    tracing::warn!(claim = claim, "unknown permission claim — failing closed");
    None
}

fn filter_op_matches(op: &str, actual: Option<&Value>, expected: Option<&Value>) -> bool {
    match op {
        "eq" => match (actual, expected) {
            (Some(a), Some(e)) => a == e,
            _ => false,
        },
        other => {
            tracing::warn!(
                op = other,
                "unsupported row-filter operator — failing closed"
            );
            false
        }
    }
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

fn updated_response(resource_name: &str, record: Record, allowed_fields: &[FieldRow]) -> Response {
    let data = to_resource_object(resource_name, record, allowed_fields);
    Document::new(data).into_response()
}

/// Validate the JSON:API envelope and the resource attributes together,
/// aggregating every failure into one response.
///
/// - `envelope_extras`: members of `data` that aren't JSON:API standard (i.e.
///   anything other than `type`/`id`/`lid`/`attributes`/`relationships`/
///   `links`/`meta`). Each is flagged as `unknown_field` with pointer
///   `/data/<key>`.
/// - `attributes` ∩ `allowed_fields`: attributes outside the role+action's
///   allowed set are flagged as `unknown_field` at `/data/attributes/<key>`.
/// - For each allowed field, run required + type-shape + declared rules,
///   returning a projected map ready to persist as the JSONB `data` column.
fn project_and_validate(
    attributes: &Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed_names: HashSet<&str> = allowed_fields.iter().map(|f| f.name.as_str()).collect();

    // Envelope-level unknowns get absolute pointers (`/data/<key>`) so the
    // client knows the problem is the JSON:API envelope, not the attributes.
    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for key in attributes.keys() {
        if !allowed_names.contains(key.as_str()) {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
        }
    }

    for field in allowed_fields {
        match attributes.get(&field.name) {
            None | Some(Value::Null) => {
                if field.required && !has_default(field) {
                    v.push(&field.name, "required", "must not be empty");
                }
            }
            Some(value) => {
                validate_field_value(&mut v, field, value);
                out.insert(field.name.clone(), value.clone());
            }
        }
    }

    v.finish().map(|()| out)
}

/// PATCH-flavored variant of `project_and_validate`: only the attributes the
/// client actually sent are projected and type-checked. A required field
/// that isn't present in the request body is preserved — that's the whole
/// point of a partial update. Envelope-level unknowns and unknown attribute
/// names are still flagged with the same pointers as the create path.
fn project_partial(
    attributes: &Map<String, Value>,
    envelope_extras: &Map<String, Value>,
    allowed_fields: &[FieldRow],
) -> Result<Map<String, Value>, ValidationErrors> {
    let mut v = Validator::new();
    let mut out = Map::new();
    let allowed: HashMap<&str, &FieldRow> = allowed_fields
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();

    for key in envelope_extras.keys() {
        v.push(
            data_pointer_for(key),
            "unknown_field",
            format!("`{key}` is not a permitted member of `data`"),
        );
    }

    for (key, value) in attributes {
        let Some(field) = allowed.get(key.as_str()) else {
            v.push(
                key.clone(),
                "unknown_field",
                format!("field `{key}` is not allowed"),
            );
            continue;
        };
        // PATCH semantics for a literal-null on a required field: callers
        // can't blank out a required column via partial update. Allow null
        // through only for optional fields so JSONB merge stores it.
        if matches!(value, Value::Null) {
            if field.required {
                v.push(&field.name, "required", "must not be empty");
                continue;
            }
            out.insert(field.name.clone(), Value::Null);
            continue;
        }
        validate_field_value(&mut v, field, value);
        out.insert(field.name.clone(), value.clone());
    }

    v.finish().map(|()| out)
}

/// Build the absolute JSON pointer `/data/<key>` with RFC 6901 escaping for
/// `~` and `/` inside the key. Used when reporting envelope-level errors,
/// where the `/data/attributes/` prefix applied by [`field_to_pointer`] would
/// be wrong.
fn data_pointer_for(key: &str) -> String {
    let mut out = String::with_capacity("/data/".len() + key.len());
    out.push_str("/data/");
    for c in key.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
    out
}

/// A field has a usable default when `default_value` is `Some(non-null)`.
/// The YAML sync stores `Value::Null` in the JSONB column for fields without
/// a declared default, so `Option::is_none()` alone is not enough — it would
/// treat every field as having a default and skip the `required` check.
const fn has_default(field: &FieldRow) -> bool {
    !matches!(field.default_value, None | Some(Value::Null))
}

fn validate_field_value(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    match field.field_type.as_str() {
        "string" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if field.required {
                if let Err((code, msg)) = required_str(s) {
                    v.push(name, code, msg);
                }
            }
            if let Err((code, msg)) = max_length(s, STRING_MAX) {
                v.push(name, code, msg);
            }
        }
        "text" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            if let Err((code, msg)) = max_length(s, TEXT_MAX) {
                v.push(name, code, msg);
            }
        }
        "number" if !value.is_number() => {
            v.push(name, "invalid_type", "must be a number");
            return;
        }
        "boolean" if !value.is_boolean() => {
            v.push(name, "invalid_type", "must be a boolean");
            return;
        }
        "datetime" | "timestamp" if !value.is_string() => {
            v.push(name, "invalid_type", "must be an ISO 8601 datetime string");
            return;
        }
        "uuid" | "relation" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a UUID string");
                return;
            };
            if Uuid::parse_str(s).is_err() {
                v.push(name, "invalid_uuid", "must be a valid UUID");
            }
        }
        "enum" => {
            let Some(s) = value.as_str() else {
                v.push(name, "invalid_type", "must be a string");
                return;
            };
            let allowed: Vec<&str> = field
                .enum_values
                .as_ref()
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if let Err((code, msg)) = one_of(s, &allowed) {
                v.push(name, code, msg);
            }
        }
        // `json` accepts any shape; unknown types pass through untouched.
        _ => {}
    }
    apply_declared_validations(v, field, value);
}

/// Run the per-field declarative `validations` rules (`minLength`, `integer`,
/// `min`, `max`, …) loaded from the field's `validations` JSONB. Skips when
/// the value's JSON shape doesn't match the rule (e.g. `minLength` on a
/// number) — the type-specific check above already reported that.
fn apply_declared_validations(v: &mut Validator, field: &FieldRow, value: &Value) {
    let name = field.name.as_str();
    let Some(arr) = field.validations.as_ref().and_then(Value::as_array) else {
        return;
    };
    for rule in arr {
        let Some(obj) = rule.as_object() else {
            v.push(name, "invalid_rule", "validation rule must be an object");
            continue;
        };
        let Some(rule_name) = obj.get("rule").and_then(Value::as_str) else {
            v.push(name, "invalid_rule", "validation rule is missing `rule`");
            continue;
        };
        match rule_name {
            "minLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(min) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`minLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = rules::min_length(s, min) {
                    v.push(name, code, msg);
                }
            }
            "maxLength" => {
                let Some(s) = value.as_str() else { continue };
                let Some(max) = rule_usize(obj) else {
                    v.push(
                        name,
                        "invalid_rule",
                        "`maxLength` needs a non-negative integer `value`",
                    );
                    continue;
                };
                if let Err((code, msg)) = max_length(s, max) {
                    v.push(name, code, msg);
                }
            }
            "integer" => {
                let Some(n) = value.as_f64() else { continue };
                if let Err((code, msg)) = rules::integer(n) {
                    v.push(name, code, msg);
                }
            }
            "min" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`min` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::min(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "max" => {
                let Some(n) = value.as_f64() else { continue };
                let Some(threshold) = obj.get("value").and_then(Value::as_f64) else {
                    v.push(name, "invalid_rule", "`max` needs a numeric `value`");
                    continue;
                };
                if let Err((code, msg)) = rules::max(n, threshold) {
                    v.push(name, code, msg);
                }
            }
            "pattern" => {
                v.push(
                    name,
                    "invalid_rule",
                    "`pattern` validation is not yet implemented",
                );
            }
            other => {
                v.push(
                    name,
                    "invalid_rule",
                    format!("unknown validation rule `{other}`"),
                );
            }
        }
    }
}

fn rule_usize(obj: &Map<String, Value>) -> Option<usize> {
    let n = obj.get("value")?.as_u64()?;
    usize::try_from(n).ok()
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
// `Action::Import` based on the matched path, so the role/permission check
// is done by the time we get here.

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

    // state
    //     .otel
    //     .counter("csv.import.requests")
    //     .attr("resource", resource_name.clone())
    //     .inc();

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

    match action {
        ImportAction::Preview => preview_branch(&state, &ctx, &parsed, &resource_name),
        ImportAction::Import => {
            let created_by = principal.as_ref().map(|p| p.user().id);
            import_branch(state, ctx, parsed, created_by, resource_name).await
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ImportAction {
    Preview,
    Import,
}

fn bad_request(code: &'static str, detail: impl Into<String>) -> Response {
    ErrorDocument::single(StatusCode::BAD_REQUEST, code, "Bad Request", detail)
        .into_response_with(StatusCode::BAD_REQUEST)
}

fn preview_branch(
    _state: &AppState,
    ctx: &ResourceContext,
    parsed: &csv_import::ParsedCsv,
    resource_name: &str,
) -> Response {
    // let start = Instant::now();
    let report = preview(parsed, &ctx.allowed_fields);
    #[allow(clippy::cast_precision_loss)]
    // let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    // state
    //     .otel
    //     .histogram("csv.import.preview.duration_ms")
    //     .attr("resource", resource_name.to_owned())
    //     .record(elapsed_ms);
    preview_response(resource_name, &report)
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
    if let Err(err) = Fields::new(state.db.clone())
        .list(FieldsFilter {
            resource_id: Some(ctx.resource.id),
        })
        .await
    {
        tracing::error!(error = %err, resource = %resource_name, "fields load failed");
        return internal_error("import failed");
    }

    let validated = match validate_rows(&parsed, &ctx.allowed_fields) {
        Ok(v) => v,
        Err(errs) => {
            // state
            //     .otel
            //     .counter("csv.import.validation.failed")
            //     .attr("resource", resource_name.clone())
            //     .add(u64::try_from(errs.len()).unwrap_or(u64::MAX));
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

    let db = state.db.clone();
    let (import_id, row_ids) =
        match stage_rows(&db, ctx.resource.id, created_by, total_rows, validated).await {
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
            return internal_error("import failed");
        }
    };

    if let Err(resp) = stamp_batch_id(&db, import_id, dispatched.batch_id).await {
        return resp;
    }

    // state
    //     .otel
    //     .counter("csv.import.batches.dispatched")
    //     .attr("resource", resource_name.clone())
    //     .inc();
    // state
    //     .otel
    //     .histogram("csv.import.rows.queued")
    //     .attr("resource", resource_name.clone())
    //     .record(f64::from(total_rows));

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
    });

    Document::new(response).into_response_with(StatusCode::ACCEPTED)
}

/// Persist the validated rows as one `csv_imports` row + N `csv_import_rows`
/// rows in a single transaction. Returns `(import_id, row_ids)` in row-index
/// order so callers can chunk the ids into per-job slices.
async fn stage_rows(
    db: &Arc<dyn Database>,
    resource_id: Uuid,
    created_by: Option<Uuid>,
    total_rows: i32,
    validated: Vec<csv_import::ValidatedRow>,
) -> Result<(Uuid, Vec<Uuid>), Response> {
    let imports = CsvImports::new(db.clone());
    let import_rows = CsvImportRows::new(db.clone());

    let mut tx = db.begin().await.map_err(|err| {
        tracing::error!(error = %err, "begin transaction failed");
        internal_error("import failed")
    })?;

    let import_id = imports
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
            internal_error("import failed")
        })?;

    let row_inputs: Vec<CreateCsvImportRow> = validated
        .into_iter()
        .map(|r| CreateCsvImportRow {
            row_index: i32::try_from(r.row_index).unwrap_or(i32::MAX),
            payload: Value::Object(r.attributes),
        })
        .collect();

    let row_ids = import_rows
        .create_many_in(&mut *tx, import_id, &row_inputs)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_import_rows bulk insert failed");
            internal_error("import failed")
        })?;

    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "stage commit failed");
        internal_error("import failed")
    })?;

    Ok((import_id, row_ids))
}

/// Stamp `csv_imports.batch_id` after the queue accepts the batch. Separate
/// transaction so the dispatcher can fail without leaving a half-staged
/// import row.
async fn stamp_batch_id(
    db: &Arc<dyn Database>,
    import_id: Uuid,
    batch_id: Uuid,
) -> Result<(), Response> {
    let imports = CsvImports::new(db.clone());
    let mut tx = db.begin().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp begin failed");
        internal_error("import failed")
    })?;
    imports
        .set_batch_id_in(&mut *tx, import_id, batch_id)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "csv_imports.batch_id update failed");
            internal_error("import failed")
        })?;
    tx.commit().await.map_err(|err| {
        tracing::error!(error = %err, "batch-id-stamp commit failed");
        internal_error("import failed")
    })?;
    Ok(())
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
