//! `WebhookService` — CRUD over the `webhooks` table, composing the
//! `db::Webhooks` repository + the `Ledger` for audit.
//!
//! Mirrors [`RegistryResourceService`](crate::services::registry_resource): the
//! repository calls, the input → `CreateWebhook`/`UpdateWebhook` translation
//! (lowering the wire `headers`/`retry_config`/`field_ids` into jsonb), and the
//! `audit::record` writes live here; the handlers stay thin and only format the
//! JSON:API response. `secret` is never surfaced — [`AsResource`] builds the
//! attributes explicitly.

use std::sync::Arc;

use db::{CreateWebhook, Database, UpdateWebhook, WebhookRow, Webhooks};
use ledger::{Actor, Ledger};
use queue::{Queue, QueueExt};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::ApiError;
use crate::http::inputs::{CreateWebhookInput, RetryConfigInput, UpdateWebhookInput};
use crate::http::jsonapi::{AsResource, Resource};
use crate::jobs::WebhookDeliveryJob;
use crate::services::audit;

/// JSON:API `type` for webhook objects.
pub(crate) const TYPE_NAME: &str = "webhooks";

impl AsResource for WebhookRow {
    fn as_resource(&self) -> Resource {
        Resource {
            type_name: TYPE_NAME,
            id: self.id.to_string(),
            // `secret` is intentionally never included.
            attributes: json!({
                "name": self.name,
                "url": self.url,
                "event_pattern": self.event_pattern,
                "enabled": self.enabled,
                "headers": self.headers,
                "retry_config": self.retry_config,
                "field_ids": self.field_ids,
                "created_at": self.created_at,
                "updated_at": self.updated_at,
            }),
            relationships: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct WebhookService {
    pub(crate) db: Arc<dyn Database>,
    pub(crate) ledger: Arc<dyn Ledger>,
    pub(crate) queue: Arc<dyn Queue>,
}

impl WebhookService {
    pub(crate) fn new(
        db: Arc<dyn Database>,
        ledger: Arc<dyn Ledger>,
        queue: Arc<dyn Queue>,
    ) -> Self {
        Self { db, ledger, queue }
    }

    fn repo(&self) -> Webhooks {
        Webhooks::new(Arc::clone(&self.db))
    }

    /// List every webhook.
    pub(crate) async fn list(&self) -> Result<Vec<WebhookRow>, ApiError> {
        Ok(self.repo().list().await?)
    }

    /// Fetch a single webhook by id, or `NotFound`.
    pub(crate) async fn get(&self, id: Uuid) -> Result<WebhookRow, ApiError> {
        self.repo().get(id).await?.ok_or(ApiError::NotFound)
    }

    /// Create a webhook from a validated input, then record a `webhook.created`
    /// audit entry.
    pub(crate) async fn create(
        &self,
        input: CreateWebhookInput,
        actor: Option<Actor>,
    ) -> Result<WebhookRow, ApiError> {
        let headers = match input.headers {
            Some(h) => Some(serde_json::to_value(h)?),
            None => None,
        };
        let retry_config = input.retry_config.as_ref().map(retry_config_to_value);
        let field_ids = match input.field_ids {
            Some(ids) => Some(serde_json::to_value(ids)?),
            None => None,
        };

        let row = self
            .repo()
            .create(CreateWebhook {
                name: input.name,
                url: input.url,
                event_pattern: input.event_pattern,
                enabled: input.enabled,
                headers,
                retry_config,
                field_ids,
            })
            .await?;
        audit::record(
            &self.ledger,
            actor,
            "webhook.created",
            audit::object("webhook", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Apply a partial update from a validated input, then record a
    /// `webhook.updated` audit entry. Returns `NotFound` when the row does not
    /// exist.
    pub(crate) async fn update(
        &self,
        id: Uuid,
        input: UpdateWebhookInput,
        actor: Option<Actor>,
    ) -> Result<WebhookRow, ApiError> {
        let headers = match input.headers {
            Some(Some(h)) => Some(Some(serde_json::to_value(h)?)),
            Some(None) => Some(None),
            None => None,
        };
        let retry_config = input
            .retry_config
            .map(|opt| opt.as_ref().map(retry_config_to_value));
        let field_ids = match input.field_ids {
            Some(Some(ids)) => Some(Some(serde_json::to_value(ids)?)),
            Some(None) => Some(None),
            None => None,
        };

        let row = self
            .repo()
            .update(
                id,
                UpdateWebhook {
                    url: input.url,
                    event_pattern: input.event_pattern,
                    enabled: input.enabled,
                    headers,
                    retry_config,
                    field_ids,
                },
            )
            .await?
            .ok_or(ApiError::NotFound)?;
        audit::record(
            &self.ledger,
            actor,
            "webhook.updated",
            audit::object("webhook", row.id),
            serde_json::to_value(&row).ok(),
        )
        .await;
        Ok(row)
    }

    /// Delete a webhook, recording a `webhook.deleted` audit entry. Returns
    /// `NotFound` when no row was removed.
    pub(crate) async fn delete(&self, id: Uuid, actor: Option<Actor>) -> Result<(), ApiError> {
        if self.repo().delete(id).await? {
            audit::record(
                &self.ledger,
                actor,
                "webhook.deleted",
                audit::object("webhook", id),
                None,
            )
            .await;
            Ok(())
        } else {
            Err(ApiError::NotFound)
        }
    }

    /// Fan an `event` out to every enabled webhook whose `event_pattern`
    /// matches, enqueuing one [`WebhookDeliveryJob`] each. Best-effort: a
    /// listing or enqueue failure is logged and swallowed so it never turns a
    /// successful record mutation into a failed request. Called by the dynamic
    /// [`ResourceService`](crate::services::resource) after create/replace/
    /// update/delete.
    pub(crate) async fn dispatch_event(&self, event: &str, payload: Value) {
        let webhooks = match self.repo().list().await {
            Ok(rows) => rows,
            Err(err) => {
                tracing::error!(error = %err, event, "load webhooks for dispatch failed");
                return;
            }
        };

        for hook in webhooks {
            if !hook.enabled || !event_matches(&hook.event_pattern, event) {
                continue;
            }
            let job = WebhookDeliveryJob {
                webhook_id: hook.id,
                event: event.to_owned(),
                payload: payload.clone(),
            };
            if let Err(err) = self.queue.dispatch(job).await {
                tracing::warn!(error = %err, webhook_id = %hook.id, event, "webhook dispatch failed");
            }
        }
    }
}

/// Match an event name against a webhook's `event_pattern`. Supports:
///   - `*` — matches every event;
///   - a trailing `.*` wildcard — `posts.*` matches `posts.created`,
///     `posts.comments.added`, … (any event under the `posts.` prefix);
///   - otherwise an exact, case-sensitive match.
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

/// Store the wire retry-config as the camelCase jsonb shape the rest of the
/// system (and the delivery job) expects.
fn retry_config_to_value(rc: &RetryConfigInput) -> Value {
    json!({
        "maxAttempts": rc.max_attempts,
        "backoffMultiplier": rc.backoff_multiplier,
        "initialDelayMs": rc.initial_delay_ms,
        "maxDelayMs": rc.max_delay_ms,
    })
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
        // The bare prefix is not itself a match …
        assert!(!event_matches("posts.*", "posts"));
        // … and a longer name sharing the prefix text must not match.
        assert!(!event_matches("posts.*", "postscript.created"));
    }
}
