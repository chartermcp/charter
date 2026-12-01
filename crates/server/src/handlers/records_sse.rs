//! Server-Sent Events for the same `GET /v1/{resource}` and
//! `GET /v1/{resource}/{id}` URIs as JSON:API, selected by `Accept`.

use std::convert::Infallible;
use std::time::Duration;

use axum::http::{HeaderMap, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::stream::{self, StreamExt};
use kernel::db::DbFilter;
use kernel::v1::list_query::ListOptions;
use kernel::v1::{LifecycleNotice, ResourceContext, RowScope, attributes_match_filters};
use kernel::validation::Document;
use serde_json::{Map, Value};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use uuid::Uuid;

/// Media type for Server-Sent Events (HTML Living Standard / `EventSource`).
pub(crate) const EVENT_STREAM: &str = "text/event-stream";

/// True when `Accept` prefers `text/event-stream` over JSON:API / JSON.
///
/// Missing `Accept`, empty, or `*/*` alone keeps JSON:API (backward compatible).
#[must_use]
pub(crate) fn prefers_event_stream(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    best_media(raw) == MediaKind::EventStream
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaKind {
    EventStream,
    JsonApi,
    Other,
}

fn best_media(accept: &str) -> MediaKind {
    let mut best_q = -1.0_f32;
    let mut best = MediaKind::Other;
    for part in accept.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut name = part;
        let mut q = 1.0_f32;
        if let Some((n, params)) = part.split_once(';') {
            name = n.trim();
            for param in params.split(';') {
                let param = param.trim();
                if let Some(v) = param.strip_prefix("q=")
                    && let Ok(parsed) = v.trim().parse::<f32>()
                {
                    q = parsed;
                }
            }
        }
        let kind = classify_media(name);
        if kind == MediaKind::Other {
            continue;
        }
        if q > best_q
            || (q.total_cmp(&best_q) == std::cmp::Ordering::Equal && kind == MediaKind::EventStream)
        {
            best_q = q;
            best = kind;
        }
    }
    best
}

fn classify_media(name: &str) -> MediaKind {
    let name = name.trim().to_ascii_lowercase();
    if name == EVENT_STREAM {
        return MediaKind::EventStream;
    }
    if name == "application/vnd.api+json"
        || name == "application/json"
        || name == "application/*"
        || name == "*/*"
    {
        // `*/*` and `application/*` count as JSON:API preference so bare
        // browsers and generic clients keep the document response.
        return MediaKind::JsonApi;
    }
    MediaKind::Other
}

/// Build an SSE response from an already-subscribed receiver and a snapshot.
///
/// Callers must [`subscribe`](crate::services::lifecycle_bus::LifecycleEventBus::subscribe)
/// **before** reading the snapshot so mutations that land during the read are
/// still delivered on the live half of the stream.
pub(crate) fn resource_sse_response(
    rx: broadcast::Receiver<LifecycleNotice>,
    ctx: &ResourceContext,
    opts: &ListOptions,
    snapshot: &Document<Value>,
    record_id: Option<Uuid>,
) -> Response {
    let resource_name = ctx.resource.name.clone();
    let allowed: Vec<String> = ctx.allowed_fields.iter().map(|f| f.name.clone()).collect();
    let select = opts.select.clone();
    let query_filters = opts.filters.clone();
    let row_filters = match &ctx.row_scope {
        RowScope::AllowAll => Vec::new(),
        RowScope::MatchNone => {
            // Snapshot is already empty / 404; still open the stream but never
            // forward lifecycle events.
            vec![impossible_filter()]
        }
        RowScope::Filters(filters) => filters.clone(),
    };

    let snapshot_event = match Event::default().event("snapshot").json_data(snapshot) {
        Ok(ev) => ev,
        Err(err) => {
            tracing::error!(error = %err, "sse snapshot serialize failed");
            return (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "failed to serialize snapshot",
            )
                .into_response();
        }
    };

    let live = BroadcastStream::new(rx).filter_map(move |item| {
        let resource_name = resource_name.clone();
        let allowed = allowed.clone();
        let select = select.clone();
        let query_filters = query_filters.clone();
        let row_filters = row_filters.clone();
        async move {
            let notice = match item {
                Ok(n) => n,
                Err(BroadcastStreamRecvError::Lagged(_)) => return None,
            };
            if notice.event.resource != resource_name {
                return None;
            }
            if let Some(id) = record_id
                && notice.record_id != id
            {
                return None;
            }
            let payload = scoped_lifecycle_payload(
                &notice,
                &row_filters,
                &query_filters,
                &allowed,
                select.as_deref(),
            )?;
            let event_name = notice.event.as_str();
            match Event::default()
                .event(event_name)
                .id(notice.record_id.to_string())
                .json_data(payload)
            {
                Ok(ev) => Some(Ok::<Event, Infallible>(ev)),
                Err(err) => {
                    tracing::warn!(error = %err, "sse lifecycle serialize failed");
                    None
                }
            }
        }
    });

    let stream = stream::once(async move { Ok::<Event, Infallible>(snapshot_event) }).chain(live);

    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keepalive"),
        )
        .into_response()
}

fn impossible_filter() -> DbFilter {
    DbFilter {
        field: "__sse_match_none__".to_owned(),
        kind: kernel::db::FieldKind::Text,
        op: kernel::db::DbFilterOp::Eq,
        value: kernel::db::DbFilterValue::Text("__never__".to_owned()),
        column: None,
        relation: None,
    }
}

/// Build a subscriber-safe lifecycle payload, or `None` when neither image is
/// in scope. Out-of-scope `before` / `after` images are redacted to JSON null
/// so crossing a row filter never leaks attributes GET would hide.
fn scoped_lifecycle_payload(
    notice: &LifecycleNotice,
    row_filters: &[DbFilter],
    query_filters: &[DbFilter],
    allowed: &[String],
    select: Option<&[String]>,
) -> Option<Value> {
    let combined: Vec<DbFilter> = row_filters
        .iter()
        .chain(query_filters.iter())
        .cloned()
        .collect();
    let before = notice.payload.get("before");
    let after = notice.payload.get("after");
    let before_ok = combined.is_empty()
        || before
            .filter(|v| !v.is_null())
            .is_some_and(|v| attributes_match_filters(v, &combined));
    let after_ok = combined.is_empty()
        || after
            .filter(|v| !v.is_null())
            .is_some_and(|v| attributes_match_filters(v, &combined));
    if !before_ok && !after_ok {
        return None;
    }

    let Some(obj) = notice.payload.as_object() else {
        return Some(project_lifecycle_payload(&notice.payload, allowed, select));
    };
    let mut redacted = Map::new();
    for (key, value) in obj {
        if key == "before" {
            if before_ok {
                redacted.insert(key.clone(), value.clone());
            } else {
                redacted.insert(key.clone(), Value::Null);
            }
        } else if key == "after" {
            if after_ok {
                redacted.insert(key.clone(), value.clone());
            } else {
                redacted.insert(key.clone(), Value::Null);
            }
        } else {
            redacted.insert(key.clone(), value.clone());
        }
    }
    Some(project_lifecycle_payload(
        &Value::Object(redacted),
        allowed,
        select,
    ))
}

fn project_lifecycle_payload(
    payload: &Value,
    allowed: &[String],
    select: Option<&[String]>,
) -> Value {
    let names: std::collections::HashSet<&str> = match select {
        Some(sel) if !sel.is_empty() => sel.iter().map(String::as_str).collect(),
        _ => allowed.iter().map(String::as_str).collect(),
    };
    let Some(obj) = payload.as_object() else {
        return payload.clone();
    };
    let mut out = Map::new();
    for (key, value) in obj {
        if key == "before" || key == "after" {
            if value.is_null() {
                out.insert(key.clone(), Value::Null);
            } else if let Some(inner) = value.as_object() {
                let projected: Map<String, Value> = inner
                    .iter()
                    .filter(|(k, _)| {
                        *k == "id"
                            || *k == "created_at"
                            || *k == "updated_at"
                            || names.contains(k.as_str())
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                out.insert(key.clone(), Value::Object(projected));
            } else {
                out.insert(key.clone(), value.clone());
            }
        } else {
            out.insert(key.clone(), value.clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::{MediaKind, best_media, prefers_event_stream, scoped_lifecycle_payload};
    use axum::http::{HeaderMap, HeaderValue, header};
    use kernel::db::{DbFilter, DbFilterOp, DbFilterValue, FieldKind};
    use kernel::v1::{LifecycleEvent, LifecycleNotice, RecordVerb};
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn missing_accept_keeps_jsonapi() {
        assert!(!prefers_event_stream(&HeaderMap::new()));
    }

    #[test]
    fn event_stream_alone_selects_sse() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        assert!(prefers_event_stream(&headers));
    }

    #[test]
    fn jsonapi_preferred_over_sse_when_higher_q() {
        assert_eq!(
            best_media("application/vnd.api+json;q=1, text/event-stream;q=0.5"),
            MediaKind::JsonApi
        );
    }

    #[test]
    fn sse_preferred_when_higher_q() {
        assert_eq!(
            best_media("text/event-stream;q=1, application/vnd.api+json;q=0.8"),
            MediaKind::EventStream
        );
    }

    #[test]
    fn star_star_keeps_jsonapi() {
        assert_eq!(best_media("*/*"), MediaKind::JsonApi);
    }

    #[test]
    fn equal_q_prefers_sse_when_listed() {
        // Tie-break: when q is equal, Prefer event-stream if both asked.
        assert_eq!(
            best_media("application/vnd.api+json, text/event-stream"),
            MediaKind::EventStream
        );
    }

    fn owner_filter(owner: &str) -> DbFilter {
        DbFilter {
            field: "owner_id".to_owned(),
            kind: FieldKind::Text,
            op: DbFilterOp::Eq,
            value: DbFilterValue::Text(owner.to_owned()),
            column: None,
            relation: None,
        }
    }

    #[test]
    fn crossing_into_scope_redacts_out_of_scope_before() {
        let notice = LifecycleNotice {
            event: LifecycleEvent::new("posts", RecordVerb::Updated),
            record_id: Uuid::nil(),
            payload: json!({
                "event": "posts.updated",
                "resource": "posts",
                "id": Uuid::nil().to_string(),
                "before": { "owner_id": "other", "title": "secret" },
                "after": { "owner_id": "me", "title": "mine" },
                "actor": null,
                "trace": null,
            }),
        };
        let payload = scoped_lifecycle_payload(
            &notice,
            &[owner_filter("me")],
            &[],
            &["owner_id".into(), "title".into()],
            None,
        )
        .expect("after is in scope");
        assert!(payload.get("before").unwrap().is_null());
        assert_eq!(payload["after"]["title"], "mine");
        assert!(
            payload
                .get("before")
                .unwrap()
                .as_object()
                .is_none_or(|o| !o.contains_key("title")),
            "out-of-scope before must not leak attributes"
        );
    }

    #[test]
    fn entirely_out_of_scope_notice_is_dropped() {
        let notice = LifecycleNotice {
            event: LifecycleEvent::new("posts", RecordVerb::Updated),
            record_id: Uuid::nil(),
            payload: json!({
                "event": "posts.updated",
                "before": { "owner_id": "a", "title": "x" },
                "after": { "owner_id": "b", "title": "y" },
            }),
        };
        assert!(
            scoped_lifecycle_payload(
                &notice,
                &[owner_filter("me")],
                &[],
                &["owner_id".into(), "title".into()],
                None,
            )
            .is_none()
        );
    }
}
