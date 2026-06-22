//! Binds the audit-trail [`Ledger`] port into the container.
//!
//! Like the database, the concrete (sqlx-backed) ledger is built at startup and
//! handed to this provider as a ready `Arc<dyn Ledger>` to bind.

use std::sync::Arc;

use container::{Container, ServiceProvider};
use db::Ledger;

/// Binds an already-constructed [`Ledger`] port so services can resolve it as
/// `Arc<dyn Ledger>`.
pub(crate) struct LedgerProvider {
    pub(crate) ledger: Arc<dyn Ledger>,
}

impl ServiceProvider for LedgerProvider {
    fn register(&self, container: &mut Container) {
        container.bind::<dyn Ledger>(Arc::clone(&self.ledger));
    }
}
