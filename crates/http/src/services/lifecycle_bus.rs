//! Process-local broadcast of record lifecycle notices for Server-Sent Events.

use std::sync::Arc;

use database::v1::{LifecycleBroadcast, LifecycleNotice};
use tokio::sync::broadcast;

/// Shared capacity for lagged SSE subscribers. Lagged receivers skip events;
/// reconnecting clients get a fresh snapshot rather than `Last-Event-ID` replay.
const BUS_CAPACITY: usize = 1024;

/// In-memory [`LifecycleBroadcast`] backed by [`tokio::sync::broadcast`].
#[derive(Debug)]
pub(crate) struct LifecycleEventBus {
    tx: broadcast::Sender<LifecycleNotice>,
}

impl LifecycleEventBus {
    #[must_use]
    pub(crate) fn new() -> Self {
        let (tx, _rx) = broadcast::channel(BUS_CAPACITY);
        Self { tx }
    }

    /// Subscribe to future lifecycle notices on this process.
    #[must_use]
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<LifecycleNotice> {
        self.tx.subscribe()
    }
}

impl Default for LifecycleEventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl LifecycleBroadcast for LifecycleEventBus {
    fn publish(&self, notice: LifecycleNotice) {
        // No active subscribers → `SendError`; that is fine for SSE.
        drop(self.tx.send(notice));
    }
}

/// Shared handle stored on [`crate::AppState`].
pub(crate) type SharedLifecycleBus = Arc<LifecycleEventBus>;
