//! Read-only handlers for `/ledger`: a paginated, filterable index and a
//! single-record show. No write handlers — records are appended
//! programmatically via [`kernel::ledger::Ledger::append`].
//!
//! Intended to be merged under `/registry` by a parent router that owns the
//! admin/setup guards.

use std::sync::Arc;

use axum::Router;
use axum::extract::{FromRef, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use kernel::ledger::{Error, Ledger, LedgerFilter, LedgerRecord};
use kernel::validation::{Document, ErrorDocument, resource};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::http::JsonApiRespond;

fn ledger_error_response(err: Error) -> Response {
    let (code, error_code, title, detail) = err.http_parts();
    let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    ErrorDocument::single(code, error_code, title, detail).into_response_with(status)
}

/// Read-only routes for `/ledger` (paginated list) and `/ledger/{id}` (show).
pub(crate) fn routes<S>() -> Router<S>
where
    Arc<dyn Ledger>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/ledger", get(index))
        .route("/ledger/{id}", get(show))
}

/// Pagination defaults, matching the data-plane list grammar (`_limit`,
/// `_offset`): default 100 rows, hard cap 1000.
const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 1000;

/// Build the JSON:API resource object for a ledger row.
fn to_resource(r: &LedgerRecord) -> Value {
    resource(
        "ledger",
        r.id,
        json!({
            "action": r.action,
            "subject": r.subject,
            "object": r.object,
            "scope": r.scope,
            "data": r.data,
            "context": r.context,
            "idempotency_key": r.idempotency_key,
            "at": r.at,
            "created_at": r.created_at,
        }),
    )
}

/// `?action=&subject_type=&subject_id=&_limit=&_offset=` — all optional.
/// Out-of-range `_limit`/`_offset` values are clamped, not rejected.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListQuery {
    action: Option<String>,
    subject_type: Option<String>,
    subject_id: Option<String>,
    #[serde(rename = "_limit")]
    limit: Option<i64>,
    #[serde(rename = "_offset")]
    offset: Option<i64>,
}

/// Pagination state for the list response.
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

pub(crate) async fn index(
    State(ledger): State<Arc<dyn Ledger>>,
    Query(q): Query<ListQuery>,
) -> Response {
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let offset = q.offset.unwrap_or(0).max(0);
    let filter = LedgerFilter {
        action: q.action,
        subject_type: q.subject_type,
        subject_id: q.subject_id,
    };

    let rows = match ledger.list(&filter, limit, offset).await {
        Ok(rows) => rows,
        Err(err) => return ledger_error_response(err),
    };
    let total = match ledger.count(&filter).await {
        Ok(total) => total,
        Err(err) => return ledger_error_response(err),
    };

    let data: Vec<Value> = rows.iter().map(to_resource).collect();
    Document::new(data)
        .with_meta(pagination_meta(limit, offset, total))
        .into_response_with(StatusCode::OK)
}

pub(crate) async fn show(State(ledger): State<Arc<dyn Ledger>>, Path(id): Path<Uuid>) -> Response {
    let row = match ledger.get(id).await {
        Ok(Some(row)) => row,
        Ok(None) => return ledger_error_response(Error::NotFound),
        Err(err) => return ledger_error_response(err),
    };
    Document::new(to_resource(&row)).into_response_with(StatusCode::OK)
}
