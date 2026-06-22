//! Binds the backend-agnostic [`Database`] port into the container.
//!
//! The concrete (sqlx-backed) connection is built asynchronously at startup and
//! handed to this provider as a ready `Arc<dyn Database>` — the sync provider
//! only binds it, so async initialization stays out of the boot loop.

use std::sync::Arc;

use container::{Container, ServiceProvider};
use db::Database;

/// Binds an already-constructed [`Database`] port so consumers can resolve it
/// as `Arc<dyn Database>` (see [`crate::AppState::db`]).
pub(crate) struct DatabaseProvider {
    pub(crate) db: Arc<dyn Database>,
}

impl ServiceProvider for DatabaseProvider {
    fn register(&self, container: &mut Container) {
        container.bind::<dyn Database>(Arc::clone(&self.db));
    }
}
