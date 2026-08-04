//! Background job that delivers a webhook event over HTTP.
//!
//! `handle` loads the target webhook by id, POSTs the event payload to its
//! URL with any configured headers, and — when the row carries a `secret` —
//! attaches an `X-Charter-Signature: sha256=<hex>` HMAC of the body. A non-2xx
//! response or a transport error returns `Err`, so the queue retries with its
//! exponential backoff until `MAX_ATTEMPTS` is exhausted.
//!
//! Dispatched by [`WebhookService::dispatch_event`](crate::services::webhook::WebhookService::dispatch_event)
//! when a dynamic record changes and a webhook's `event_pattern` matches; it is
//! registered with the worker by [`jobs::worker`](super::worker). A deleted or
//! disabled webhook is a no-op `Ok(())` (drop, not retry), mirroring how the
//! [`ImportBatchJob`](super::import_batch::ImportBatchJob) treats a vanished
//! parent.

use std::fmt::Write as _;
use std::sync::Arc;

use async_trait::async_trait;
use db::Webhooks;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Payload for `webhooks.deliver` jobs.
///
/// Carries only the webhook id plus the event envelope; URL/headers/secret are
/// read back from the row at delivery time so config edits take effect without
/// re-enqueueing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookDeliveryJob {
    pub webhook_id: Uuid,
    pub event: String,
    pub payload: Value,
    /// W3C trace context captured when the event was dispatched, so the
    /// delivery span links back to the originating request even when the
    /// worker runs in a separate process. `serde(default)` keeps job rows
    /// already sitting in `queue_jobs` deserializable across the deploy.
    #[serde(default)]
    pub trace: Option<otel::TraceContext>,
}

#[async_trait]
impl queue::Job for WebhookDeliveryJob {
    const JOB_TYPE: &'static str = "webhooks.deliver";
    const QUEUE: &'static str = "webhooks";
    const MAX_ATTEMPTS: i32 = 5;

    async fn handle(self, ctx: queue::JobContext) -> Result<(), queue::JobError> {
        let webhook = match Webhooks::new(Arc::clone(&ctx.db))
            .get(self.webhook_id)
            .await
        {
            Ok(Some(w)) => w,
            Ok(None) => {
                tracing::warn!(webhook_id = %self.webhook_id, "webhook not found, dropping delivery");
                return Ok(());
            }
            Err(err) => {
                return Err(queue::JobError::msg(format!(
                    "load webhook({}): {err}",
                    self.webhook_id
                )));
            }
        };

        if !webhook.enabled {
            tracing::debug!(webhook_id = %self.webhook_id, "webhook disabled, skipping delivery");
            return Ok(());
        }

        // A span parented to the request that dispatched this event, so the
        // delivery shows up in the originating trace even though it runs in
        // a different process. It has to be a *new* span: the enclosing
        // `queue.job` span is already entered by the time a handler runs,
        // and a started span's parent can no longer be set.
        let scope = match self.trace.as_ref() {
            Some(trace) => ctx.telemetry.linked_span("webhooks.deliver", trace),
            None => ctx.telemetry.current(),
        };
        scope.resource(&self.event);

        let body = serde_json::to_vec(&self.payload)
            .map_err(|e| queue::JobError::msg(format!("serialize payload: {e}")))?;

        let client = reqwest::Client::new();
        let mut req = client
            .post(&webhook.url)
            .header("content-type", "application/json")
            .header("x-charter-event", &self.event);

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
            .map_err(|e| queue::JobError::msg(format!("POST {}: {e}", webhook.url)))?;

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
            // Non-2xx is retryable; the queue applies backoff up to MAX_ATTEMPTS.
            Err(queue::JobError::msg(format!(
                "webhook {} returned status {}",
                webhook.url,
                status.as_u16()
            )))
        }
    }
}

/// HMAC-SHA256 of `body` keyed by `secret`, lowercase hex. `new_from_slice`
/// accepts any key length, so this only errors in practice never — it is kept
/// fallible to avoid an `unwrap`/`expect`.
fn sign(secret: &[u8], body: &[u8]) -> Result<String, queue::JobError> {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let mut mac = <Hmac<Sha256>>::new_from_slice(secret)
        .map_err(|e| queue::JobError::msg(format!("invalid hmac key: {e}")))?;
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
        assert_eq!(
            got,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
