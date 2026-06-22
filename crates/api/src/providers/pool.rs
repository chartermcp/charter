//! Registers the native sqlx [`Pool`] as a concrete singleton.
//!
//! The pool is retained for the parts not yet on the `Database` port (the merged
//! `webhooks`/`ledger` routers via `FromRef<AppState>`, the `require_setup` gate,
//! and the setup store). Unlike the trait-object ports it is a concrete type, so
//! it uses `register`/`resolve` rather than `bind`/`resolve_dyn`.

use container::{Container, ServiceProvider};
use db::Pool;

/// Registers the sqlx connection [`Pool`] so it can be resolved as a concrete
/// singleton.
pub(crate) struct PoolProvider {
    pub(crate) pool: Pool,
}

impl ServiceProvider for PoolProvider {
    fn register(&self, container: &mut Container) {
        container.register(self.pool.clone());
    }
}
