//! Side effects the resource service fans out after a successful mutation.

use async_trait::async_trait;
use serde_json::Value;

use crate::v1::lifecycle::LifecycleEvent;

/// Outbound webhook fan-out. Implemented by the server's `WebhookService`.
#[async_trait]
pub trait WebhookDispatch: Send + Sync {
    /// Fan a typed lifecycle event out to every matching enabled webhook.
    async fn dispatch_event(&self, event: &LifecycleEvent, payload: Value);

    /// Active request trace, stamped onto import jobs and webhook payloads.
    fn trace_context(&self) -> Option<otel::TraceContext>;
}
