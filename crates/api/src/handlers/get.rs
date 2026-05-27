use std::collections::HashMap;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use db::{FieldRow, Record};
use serde_json::{Map, Value};
use uuid::Uuid;
use validation::{Document, ErrorDocument};

use crate::AppState;
use crate::context::ResourceContext;
use crate::handlers::list_query::{self, ListOptions};
use crate::handlers::read_helpers::to_resource_object;
use crate::handlers::sideload::{self, Sideload, SideloadError};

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

    let rows = match state
        .client
        .list_filtered(resource_name, &opts.to_db())
        .await
    {
        Ok(r) => r,
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_name, "list failed");
            return internal_error("failed to list records");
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
    finalize(Value::Array(data), sideload.included).into_response()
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
    let row = match state.client.get(resource_name, id).await {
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

    let sideload = match resolve_includes(&state, &ctx, &opts, std::slice::from_ref(&row)).await
    {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let data = build_object(resource_name, row, &ctx.allowed_fields, &sideload.by_parent);
    finalize(data, sideload.included).into_response()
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
        Err(SideloadError::BadRequest(errors)) => Err(ErrorDocument::from_param_errors(errors)
            .into_response_with(StatusCode::BAD_REQUEST)),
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

fn finalize(data: Value, included: Vec<Value>) -> Document<Value> {
    let doc = Document::new(data);
    if included.is_empty() {
        doc
    } else {
        doc.with_included(included)
    }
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
    let want: std::collections::HashSet<&str> = requested.iter().map(String::as_str).collect();
    allowed
        .iter()
        .filter(|f| want.contains(f.name.as_str()))
        .cloned()
        .collect()
}
