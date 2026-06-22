//! Binds the background-job [`Queue`] port into the container.
//!
//! The concrete (sqlx-backed) queue is built at startup and handed to this
//! provider as a ready `Arc<dyn Queue>` to bind.

use std::sync::Arc;

use container::{Container, ServiceProvider};
use queue::Queue;

/// Binds an already-constructed [`Queue`] port so services can resolve it as
/// `Arc<dyn Queue>`.
pub(crate) struct QueueProvider {
    pub(crate) queue: Arc<dyn Queue>,
}

impl ServiceProvider for QueueProvider {
    fn register(&self, container: &mut Container) {
        container.bind::<dyn Queue>(Arc::clone(&self.queue));
    }
}
