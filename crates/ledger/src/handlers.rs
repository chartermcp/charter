//! Read-only handlers for `/ledger`: a paginated, filterable index and a
//! single-record show.
//!
//! Each handler extracts a [`kernel::Pool`] (via `State`, so the crate composes
//! into any app state that can yield one), runs the repository, and returns a
//! JSON:API document built with the shared [`validation`] helpers. There are no
//! write handlers — records are appended programmatically via [`Ledger::append`].

use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use kernel::Pool;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, resource};

use crate::error::Error;
use crate::postgres::PostgresLedger;
use crate::repository::{Ledger, LedgerFilter, LedgerRecord};

/// Pagination defaults, matching the data-plane list grammar (`_limit`,
/// `_offset`): default 100 rows, hard cap 1000.
const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 1000;

/// Build the JSON:API resource object for a ledger row.
fn to_resource(r: &LedgerRecord) -> Value {
    resource(
        crate::TYPE_NAME,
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

/// `?action=&subject_type=&subject_id=&_limit=&_offset=` — all optional. Bad
/// integers in `_limit`/`_offset` are rejected by the `Query` extractor; valid
/// out-of-range values are clamped (limit into `1..=MAX_LIMIT`, offset to `>=0`).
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

/// Pagination state for the list response, mirroring the data-plane shape so
/// clients can drive a paged UI from a single request.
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
    State(pool): State<Pool>,
    Query(q): Query<ListQuery>,
) -> Result<impl IntoResponse, Error> {
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let offset = q.offset.unwrap_or(0).max(0);
    let filter = LedgerFilter {
        action: q.action,
        subject_type: q.subject_type,
        subject_id: q.subject_id,
    };

    let ledger = PostgresLedger::new(pool);
    let rows = ledger.list(&filter, limit, offset).await?;
    let total = ledger.count(&filter).await?;

    let data: Vec<Value> = rows.iter().map(to_resource).collect();
    Ok(Document::new(data).with_meta(pagination_meta(limit, offset, total)))
}

pub(crate) async fn show(
    State(pool): State<Pool>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, Error> {
    let row = PostgresLedger::new(pool)
        .get(id)
        .await?
        .ok_or(Error::NotFound)?;
    Ok(Document::new(to_resource(&row)))
}
