//! Background job that delivers a webhook event over HTTP.
//!
//! `handle` loads the target webhook by id, POSTs the event payload to its
//! URL with any configured headers, and — when the row carries a `secret` —
//! attaches an `X-Charter-Signature: sha256=<hex>` HMAC of the body. Each
//! attempt includes a stable `X-Charter-Delivery-Id` (the job's `delivery_id`,
//! set at enqueue). Queue retries may POST the same payload again; subscribers
//! should treat that header as an idempotency key and dedupe on it. A non-2xx
//! response or a transport error returns `Err`, so the queue retries with
//! backoff until `MAX_ATTEMPTS` is exhausted. A deleted or disabled webhook is
//! a no-op `Ok(())` (drop, not retry).
//!
//! Dispatched by [`WebhookService::dispatch_event`](crate::services::webhook::WebhookService::dispatch_event)
//! when a dynamic record changes and a webhook's `event_pattern` matches.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use database::db::Webhooks;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub use kernel::types::limits::MAX_WEBHOOK_ATTEMPTS;
use kernel::types::limits::MAX_WEBHOOK_ATTEMPTS_BUDGET;

/// Attempts allowed when the row carries no `retry_config`.
const DEFAULT_MAX_ATTEMPTS: u32 = 5;

/// Payload for `webhooks.deliver` jobs.
///
/// Carries only the webhook id plus the event envelope; URL/headers/secret are
/// read back from the row at delivery time so config edits take effect without
/// re-enqueueing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookDeliveryJob {
    pub webhook_id: Uuid,
    /// Stable for this enqueued delivery; sent as `X-Charter-Delivery-Id`.
    #[serde(default)]
    pub delivery_id: Uuid,
    pub event: String,
    pub payload: Value,
    /// W3C trace context captured at dispatch, for span linking.
    /// `serde(default)` keeps pre-deploy queue rows deserializable.
    #[serde(default)]
    pub trace: Option<otel::TraceContext>,
}

impl database::jobs::Job for WebhookDeliveryJob {
    const JOB_TYPE: &'static str = "webhooks.deliver";
    const QUEUE: &'static str = "webhooks";
    const MAX_ATTEMPTS: i32 = MAX_WEBHOOK_ATTEMPTS_BUDGET;

    async fn handle(self, ctx: database::jobs::JobContext) -> Result<(), database::jobs::JobError> {
        let webhook = match Webhooks::new(Arc::clone(&ctx.db)).get(self.webhook_id).await {
            Ok(Some(w)) => w,
            Ok(None) => {
                tracing::warn!(webhook_id = %self.webhook_id, "webhook not found, dropping delivery");
                return Ok(());
            }
            Err(err) => {
                return Err(database::jobs::JobError::msg(format!(
                    "load webhook({}): {err}",
                    self.webhook_id
                )));
            }
        };

        if !webhook.enabled {
            tracing::debug!(webhook_id = %self.webhook_id, "webhook disabled, skipping delivery");
            return Ok(());
        }

        let max_attempts = retry_max_attempts(webhook.retry_config.as_ref());
        if ctx.attempt > max_attempts {
            tracing::warn!(
                webhook_id = %self.webhook_id,
                attempt = ctx.attempt,
                max_attempts,
                "webhook retry budget exhausted, dropping delivery"
            );
            return Ok(());
        }

        // A blocked or unresolvable target won't become deliverable on retry,
        // so drop it like a disabled webhook rather than burning the retry budget.
        let addrs = match crate::jobs::ssrf::assert_public_url(&webhook.url).await {
            Ok(addrs) => addrs,
            Err(err) => {
                tracing::warn!(
                    webhook_id = %self.webhook_id,
                    url = %webhook.url,
                    error = %err,
                    "refusing webhook delivery to a non-public address"
                );
                return Ok(());
            }
        };

        let Some(host) = url::Url::parse(&webhook.url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_owned))
        else {
            tracing::warn!(
                webhook_id = %self.webhook_id,
                url = %webhook.url,
                "webhook URL has no host, dropping delivery"
            );
            return Ok(());
        };

        // Per-URL client: the process-wide pool cannot pin DNS per target.
        let client = pinned_client(&host, &addrs)?;

        // A new span parented to the dispatching request, so the delivery
        // shows up in the originating trace. Must be new: the enclosing
        // `queue.job` span is already entered, and a started span's parent
        // can no longer be set.
        let scope = match self.trace.as_ref() {
            Some(trace) => ctx.telemetry.linked_span("webhooks.deliver", trace),
            None => ctx.telemetry.current(),
        };
        scope.resource(&self.event);

        let body = serde_json::to_vec(&self.payload)
            .map_err(|e| database::jobs::JobError::msg(format!("serialize payload: {e}")))?;

        let mut req = client
            .post(&webhook.url)
            .header("content-type", "application/json")
            .header("x-charter-event", &self.event)
            .header("x-charter-delivery-id", self.delivery_id.to_string());

        if let Some(trace) = self.trace.as_ref() {
            req = req.header("traceparent", &trace.traceparent);
        }

        if let Some(Value::Object(headers)) = webhook.headers.as_ref() {
            for (key, value) in headers {
                if let Some(s) = value.as_str() {
                    req = req.header(key.as_str(), s);
                }
            }
        }

        if let Some(secret) = webhook.secret.as_deref() {
            let signature = sign(secret.as_bytes(), &body)?;
            req = req.header("x-charter-signature", format!("sha256={signature}"));
        }

        let response = scope
            .run(req.body(body).send())
            .await
            .map_err(|e| database::jobs::JobError::msg(format!("POST {}: {e}", webhook.url)))?;

        let status = response.status();
        if status.is_success() {
            tracing::info!(
                webhook_id = %self.webhook_id,
                status = status.as_u16(),
                event = %self.event,
                "webhook delivered"
            );
            Ok(())
        } else {
            // Non-2xx is retryable.
            Err(database::jobs::JobError::msg(format!(
                "webhook {} returned status {}",
                webhook.url,
                status.as_u16()
            )))
        }
    }
}

/// The row's attempt budget, capped at [`MAX_WEBHOOK_ATTEMPTS`]. Validation
/// refuses a larger budget at the door, so the cap only catches rows stored
/// before that check or edited in the database by hand.
fn retry_max_attempts(config: Option<&Value>) -> u32 {
    config
        .and_then(Value::as_object)
        .and_then(|o| o.get("maxAttempts").or_else(|| o.get("max_attempts")))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n >= 1)
        .map_or(DEFAULT_MAX_ATTEMPTS, |n| n.min(MAX_WEBHOOK_ATTEMPTS))
}

/// Client that can only dial `host` at the SSRF-vetted `addrs`. Built per
/// delivery because `resolve` is a builder option, not a per-request one.
fn pinned_client(host: &str, addrs: &[SocketAddr]) -> Result<reqwest::Client, database::jobs::JobError> {
    let Some((first, rest)) = addrs.split_first() else {
        return Err(database::jobs::JobError::msg("no vetted addresses to pin"));
    };

    let mut builder = crate::outbound::with_mozilla_roots(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            // A redirect could take a benign-looking URL into the internal
            // network after the SSRF guard already approved it; never follow one.
            .redirect(reqwest::redirect::Policy::none())
            .resolve(host, *first),
    );
    if !rest.is_empty() {
        // `resolve` overwrites the host mapping; keep every vetted address.
        builder = builder.resolve_to_addrs(host, addrs);
    }

    builder
        .build()
        .map_err(|e| database::jobs::JobError::msg(format!("http client: {e}")))
}

/// HMAC-SHA256 of `body` keyed by `secret`, lowercase hex. Kept fallible to
/// avoid an `unwrap`/`expect`, though `new_from_slice` accepts any key length
/// so this never errors in practice.
fn sign(secret: &[u8], body: &[u8]) -> Result<String, database::jobs::JobError> {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;

    let mut mac = <Hmac<Sha256>>::new_from_slice(secret)
        .map_err(|e| database::jobs::JobError::msg(format!("invalid hmac key: {e}")))?;
    mac.update(body);
    let bytes = mac.finalize().into_bytes();
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::sign;

    // RFC 4231 test case 2: key = "Jefe", data = "what do ya want for nothing?".
    #[test]
    fn hmac_sha256_known_vector() {
        let got = sign(b"Jefe", b"what do ya want for nothing?").expect("sign");
        assert_eq!(got, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }
}
