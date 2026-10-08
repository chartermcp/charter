//! Process entry for connect-then-migrate, plus the domain services.

use std::sync::Arc;

use crate::connect::{ConnectOptions, Pool, Result, connect};
use crate::db::{Database, Webhooks};
use crate::registry::{Fields, Resources};

/// A connected, migrated database and the services that use it.
pub struct Kernel {
    pool: Pool,
    db: Arc<dyn Database>,
}

impl Kernel {
    /// Open `options` and apply pending migrations.
    ///
    /// # Errors
    ///
    /// Returns the connect or migrate error.
    pub async fn boot(options: ConnectOptions) -> Result<Self> {
        let pool = connect(&options).await?;
        crate::db::migrate(&pool).await?;
        let db = crate::db::database_for_pool(&pool, otel::noop());
        Ok(Self { pool, db })
    }

    /// The pool `boot` opened.
    #[must_use]
    pub const fn pool(&self) -> &Pool {
        &self.pool
    }

    /// Registry resource mutations.
    #[must_use]
    pub fn resources(&self) -> Resources {
        Resources::new(Arc::clone(&self.db))
    }

    /// Registry field mutations.
    #[must_use]
    pub fn fields(&self) -> Fields {
        Fields::new(Arc::clone(&self.db))
    }

    /// Webhook subscription storage.
    #[must_use]
    pub fn webhooks(&self) -> Webhooks {
        Webhooks::new(Arc::clone(&self.db))
    }

    /// The `/v1` Tower service over this kernel's pool.
    #[must_use]
    pub fn v1(&self, token_key: [u8; 32]) -> crate::v1::Runtime {
        crate::v1::Runtime::new(self.pool.clone(), token_key)
    }
}
