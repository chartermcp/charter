//! `WebhookService` — outbound webhook fan-out for the dynamic data plane.
//! [`WebhookService::dispatch_event`] is called by
//! [`ResourceService`](kernel::v1::ResourceService) after each record mutation
//! to enqueue delivery jobs.

use std::sync::Arc;

use async_trait::async_trait;
use kernel::db::{Database, Webhooks};
use kernel::jobs::{Queue, QueueExt};
use kernel::v1::{LifecycleEvent, WebhookDispatch};
use serde_json::Value;
use uuid::Uuid;

use crate::jobs::WebhookDeliveryJob;

#[derive(Clone)]
pub(crate) struct WebhookService {
    pub(crate) webhooks: Webhooks,
    pub(crate) queue: Arc<dyn Queue>,
    /// Used to stamp the active request's trace context onto every dispatched
    /// job, so a delivery running in a separate worker process can link its
    /// span back to the originating request.
    pub(crate) telemetry: otel::Handle,
}

impl WebhookService {
    pub(crate) fn new(
        db: Arc<dyn Database>,
        queue: Arc<dyn Queue>,
        telemetry: otel::Handle,
    ) -> Self {
        Self {
            webhooks: Webhooks::new(db),
            queue,
            telemetry,
        }
    }

    /// Fan `event` out to every enabled webhook whose `event_pattern`
    /// matches, enqueuing one [`WebhookDeliveryJob`] each. Best-effort: a
    /// listing or enqueue failure is logged and swallowed so it never turns a
    /// successful mutation into a failed request.
    async fn fan_out(&self, event: &str, payload: Value) {
        // Loads every webhook row on each mutation that fans out — fine at
        // small scale; a registry cache would be needed for hot paths.
        let webhooks = match self.webhooks.list().await {
            Ok(rows) => rows,
            Err(err) => {
                tracing::error!(error = %err, event, "load webhooks for dispatch failed");
                return;
            }
        };

        let trace = self.telemetry.trace_context();

        for hook in webhooks {
            if !hook.enabled || !event_matches(&hook.event_pattern, event) {
                continue;
            }
            let payload = project_payload(&payload, hook.field_ids.as_ref());
            let job = WebhookDeliveryJob {
                webhook_id: hook.id,
                delivery_id: Uuid::new_v4(),
                event: event.to_owned(),
                payload,
                trace: trace.clone(),
            };
            if let Err(err) = self.queue.dispatch(job).await {
                tracing::warn!(error = %err, webhook_id = %hook.id, event, "webhook dispatch failed");
            }
        }
    }
}

#[async_trait]
impl WebhookDispatch for WebhookService {
    async fn dispatch_event(&self, event: &LifecycleEvent, payload: Value) {
        self.fan_out(&event.as_str(), payload).await;
    }

    fn trace_context(&self) -> Option<otel::TraceContext> {
        self.telemetry.trace_context()
    }
}

/// Match an event name against a webhook's `event_pattern`: `*` matches
/// everything, a trailing `.*` matches any event under that prefix, a
/// leading `*.` matches that verb on any resource, else exact case-sensitive
/// match.
fn event_matches(pattern: &str, event: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        return event
            .rsplit_once('.')
            .is_some_and(|(_, verb)| verb == suffix);
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return event
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'));
    }
    pattern == event
}

/// Keep only named keys on `before`/`after` when `field_ids` is a non-empty
/// string array. Unknown shapes pass through unchanged.
fn project_payload(payload: &Value, field_ids: Option<&Value>) -> Value {
    let Some(keys) = field_ids.and_then(Value::as_array) else {
        return payload.clone();
    };
    let names: std::collections::HashSet<&str> = keys.iter().filter_map(Value::as_str).collect();
    if names.is_empty() {
        return payload.clone();
    }
    let Some(obj) = payload.as_object() else {
        return payload.clone();
    };
    let mut out = serde_json::Map::new();
    for (key, value) in obj {
        if key == "before" || key == "after" {
            if let Some(inner) = value.as_object() {
                let projected: serde_json::Map<String, Value> = inner
                    .iter()
                    .filter(|(k, _)| *k == "id" || names.contains(k.as_str()))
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
    use super::{event_matches, project_payload};
    use serde_json::json;

    #[test]
    fn star_matches_everything() {
        assert!(event_matches("*", "posts.created"));
        assert!(event_matches("*", "anything"));
    }

    #[test]
    fn exact_match() {
        assert!(event_matches("posts.created", "posts.created"));
        assert!(!event_matches("posts.created", "posts.updated"));
    }

    #[test]
    fn prefix_wildcard_matches_under_segment() {
        assert!(event_matches("posts.*", "posts.created"));
        assert!(event_matches("posts.*", "posts.comments.added"));
    }

    #[test]
    fn prefix_wildcard_requires_dot_boundary() {
        assert!(!event_matches("posts.*", "posts"));
        assert!(!event_matches("posts.*", "postscript.created"));
    }

    #[test]
    fn leading_wildcard_matches_verb_on_any_resource() {
        assert!(event_matches("*.created", "posts.created"));
        assert!(event_matches("*.created", "comments.created"));
        assert!(!event_matches("*.created", "posts.updated"));
        assert!(!event_matches("*.created", "created"));
    }

    /// Alpha limitation: `items.*` still matches a parser PATCH that sets
    /// `parse_status` to `complete`. `fieldIds` only trims the payload — it
    /// does not skip delivery. Workers must gate on `after.parse_status ==
    /// "pending"` themselves.
    #[test]
    fn items_star_still_matches_parser_complete_updates() {
        assert!(event_matches("items.*", "items.updated"));
        let payload = json!({
            "event": "items.updated",
            "resource": "items",
            "id": "11111111-1111-1111-1111-111111111111",
            "before": { "id": "11111111-1111-1111-1111-111111111111", "parse_status": "pending", "given_url": "https://example.com", "content": "…" },
            "after": { "id": "11111111-1111-1111-1111-111111111111", "parse_status": "complete", "given_url": "https://example.com", "content": "…" },
        });
        let trimmed = project_payload(&payload, Some(&json!(["parse_status", "given_url"])));
        assert_eq!(trimmed["after"]["parse_status"], json!("complete"));
        assert!(trimmed["after"].get("content").is_none());
        // Worker contract: only enqueue work when after.parse_status is pending.
        assert_ne!(trimmed["after"]["parse_status"], json!("pending"));
    }
}
