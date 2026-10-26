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

/// Discard webhook fan-out. Useful for Resource MCP stdio sessions and tests
/// that still want record CRUD through [`crate::v1::ResourceService`].
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopWebhookDispatch;

#[async_trait]
impl WebhookDispatch for NoopWebhookDispatch {
    async fn dispatch_event(&self, _event: &LifecycleEvent, _payload: Value) {}

    fn trace_context(&self) -> Option<otel::TraceContext> {
        None
    }
}
