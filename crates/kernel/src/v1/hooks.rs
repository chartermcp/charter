//! Side effects the resource service fans out after a successful mutation.

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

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

/// In-process notice for Server-Sent Events subscribers on resource GETs.
#[derive(Debug, Clone)]
pub struct LifecycleNotice {
    pub event: LifecycleEvent,
    pub record_id: Uuid,
    /// Same JSON shape as webhook delivery bodies.
    pub payload: Value,
}

/// Process-local fan-out of lifecycle notices (SSE). Implemented by the
/// server's in-memory bus; MCP stdio and unit tests use [`NoopLifecycleBroadcast`].
pub trait LifecycleBroadcast: Send + Sync {
    /// Publish a notice to every current subscriber. Lagging subscribers may
    /// skip events; the bus does not buffer for reconnect/`Last-Event-ID`.
    fn publish(&self, notice: LifecycleNotice);
}

/// Discard SSE fan-out.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLifecycleBroadcast;

impl LifecycleBroadcast for NoopLifecycleBroadcast {
    fn publish(&self, _notice: LifecycleNotice) {}
}
