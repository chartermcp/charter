use std::sync::Arc;

use db::{Database, Postgres};

pub struct State {
    db: Arc<dyn Database>,
}

impl State {
    pub async fn new() -> Self {
        Self {
            db: Arc::new(Postgres::from_env().await),
        }
    }

    /// Returns a reference to the database.
    #[must_use]
    pub(crate) fn db(&self) -> Arc<dyn Database> {
        self.db.clone()
    }
}
