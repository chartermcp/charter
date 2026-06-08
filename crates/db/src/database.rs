//! The backend-agnostic [`Database`] port: the DML surface HTTP handlers depend
//! on instead of a concrete client.
//!
//! Implemented by [`crate::Postgres`] (sqlx, native) and — under the `cloudflare`
//! feature — [`crate::Cloudflare`] (tokio-postgres over `worker::Socket`). The
//! trait and its row/error types compile for `wasm32-unknown-unknown` with no
//! sqlx, so the Cloudflare Worker backend can satisfy the same contract.

use serde_json::Value;
use shared::query::DbListQuery;
use uuid::Uuid;

use crate::{DatabaseResult, Record};

/// Backend-appropriate marker for the [`Database`] supertrait bound.
///
/// The native (sqlx) build runs on a multi-threaded tokio runtime and hands the
/// `Arc<dyn Database>` to axum, which requires `Send + Sync`. The Cloudflare
/// (wasm) build is single-threaded and the tokio-postgres client rides a `!Send`
/// `worker::Socket`, so the bound is dropped there.
#[cfg(not(feature = "cloudflare"))]
pub trait MaybeSendSync: Send + Sync {}
#[cfg(not(feature = "cloudflare"))]
impl<T: Send + Sync + ?Sized> MaybeSendSync for T {}

#[cfg(feature = "cloudflare")]
pub trait MaybeSendSync {}
#[cfg(feature = "cloudflare")]
impl<T: ?Sized> MaybeSendSync for T {}

/// DML surface over tables in the standard shape, agnostic to the backing store.
///
/// Deliberately small and database-centric so it's easy to fake in tests and to
/// satisfy with a non-Postgres backend. Richer Postgres-only operations (jsonb
/// containment search, restore, hard delete) stay off the port as inherent
/// methods on the concrete client. All read/update/delete operations
/// transparently skip soft-deleted rows (`deleted_at IS NOT NULL`).
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
pub trait Database: MaybeSendSync {
    /// Round-trip a trivial connectivity check; backs the readiness probe.
    async fn ping(&self) -> DatabaseResult<()>;

    /// Insert a row and return it. Validation happens above this layer.
    async fn insert(&self, table: &str, data: &Value) -> DatabaseResult<Record>;

    /// Fetch a single live row by id.
    async fn get(&self, table: &str, id: Uuid) -> DatabaseResult<Option<Record>>;

    /// Filter, sort, and paginate (all carried in `query`).
    async fn list(&self, table: &str, query: &DbListQuery) -> DatabaseResult<Vec<Record>>;

    /// Bulk-fetch live rows by id (efficient sideloading). The returned `Vec`
    /// MAY be shorter than `ids` — missing or soft-deleted rows are dropped, so
    /// callers must tolerate gaps when correlating back to the input.
    async fn list_by_ids(&self, table: &str, ids: &[Uuid]) -> DatabaseResult<Vec<Record>>;

    /// Count rows: `None` counts every live row; `Some` counts rows matching the
    /// query's `filters` (ignoring its limit/offset/sort).
    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> DatabaseResult<i64>;

    /// Replace a live row's `data` wholesale.
    async fn update(&self, table: &str, id: Uuid, data: &Value)
    -> DatabaseResult<Option<Record>>;

    /// Soft-delete a live row (sets `deleted_at`). Returns whether a row changed.
    async fn delete(&self, table: &str, id: Uuid) -> DatabaseResult<bool>;
}
