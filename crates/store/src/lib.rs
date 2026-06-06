//! Storage port: the backend-agnostic [`Store`] trait that HTTP handlers depend
//! on instead of a concrete database client.
//!
//! Compiles for `wasm32-unknown-unknown` with default features (no sqlx), so a
//! Cloudflare Worker backend (D1/KV) can implement the same trait the native
//! Postgres `db::Client` does. The `sqlx` feature adds the `FromRow` derive on
//! [`Record`] and the `From<sqlx::Error>` classification on [`Error`].

use serde_json::Value;
use shared::query::DbListQuery;
use uuid::Uuid;

mod error;
mod record;

pub use error::{Error, Result};
pub use record::Record;

/// DML surface over tables in the standard shape, agnostic to the backing store.
///
/// Deliberately small and database-centric so it's easy to fake in tests and to
/// satisfy with a non-Postgres backend. Richer Postgres-only operations (jsonb
/// containment search, restore, hard delete) stay off the port as inherent
/// methods on the concrete client. All read/update/delete operations
/// transparently skip soft-deleted rows (`deleted_at IS NOT NULL`).
#[async_trait::async_trait]
pub trait Store: Send + Sync {
    /// Round-trip a trivial connectivity check; backs the readiness probe.
    async fn ping(&self) -> Result<()>;

    /// Insert a row and return it. Validation happens above this layer.
    async fn insert(&self, table: &str, data: &Value) -> Result<Record>;

    /// Fetch a single live row by id.
    async fn get(&self, table: &str, id: Uuid) -> Result<Option<Record>>;

    /// Filter, sort, and paginate (all carried in `query`).
    async fn list(&self, table: &str, query: &DbListQuery) -> Result<Vec<Record>>;

    /// Bulk-fetch live rows by id (efficient sideloading). The returned `Vec`
    /// MAY be shorter than `ids` — missing or soft-deleted rows are dropped, so
    /// callers must tolerate gaps when correlating back to the input.
    async fn list_by_ids(&self, table: &str, ids: &[Uuid]) -> Result<Vec<Record>>;

    /// Count rows: `None` counts every live row; `Some` counts rows matching the
    /// query's `filters` (ignoring its limit/offset/sort).
    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> Result<i64>;

    /// Replace a live row's `data` wholesale.
    async fn update(&self, table: &str, id: Uuid, data: &Value) -> Result<Option<Record>>;

    /// Soft-delete a live row (sets `deleted_at`). Returns whether a row changed.
    async fn delete(&self, table: &str, id: Uuid) -> Result<bool>;
}
