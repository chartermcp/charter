//! `WebhookService` — outbound webhook fan-out for the dynamic data plane.
//! [`WebhookService::dispatch_event`] is called by
//! [`ResourceService`](crate::services::resource) after each record mutation
//! to enqueue delivery jobs.

use std::sync::Arc;

use db::{Database, Webhooks};
use queue::{Queue, QueueExt};
use serde_json::Value;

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
    pub(crate) async fn dispatch_event(&self, event: &str, payload: Value) {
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
            let job = WebhookDeliveryJob {
                webhook_id: hook.id,
                event: event.to_owned(),
                payload: payload.clone(),
                trace: trace.clone(),
            };
            if let Err(err) = self.queue.dispatch(job).await {
                tracing::warn!(error = %err, webhook_id = %hook.id, event, "webhook dispatch failed");
            }
        }
    }
}

/// Match an event name against a webhook's `event_pattern`: `*` matches
/// everything, a trailing `.*` matches any event under that prefix, else
/// exact case-sensitive match.
fn event_matches(pattern: &str, event: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return event
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'));
    }
    pattern == event
}

#[cfg(test)]
mod tests {
    use super::event_matches;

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
}
