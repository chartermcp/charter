//! The backend-agnostic [`Database`] port: the DML surface HTTP handlers depend
//! on instead of a concrete client.
//!
//! Implemented by [`crate::Postgres`] (sqlx, native).

use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use crate::DbListQuery;
use crate::{DatabaseError, DatabaseResult, Record};

/// DML surface over tables in the standard shape, agnostic to the backing store.
///
/// Richer Postgres-only operations (jsonb containment search, restore, hard
/// delete) stay off the port as inherent methods on the concrete client. All
/// read/update/delete operations skip soft-deleted rows (`deleted_at IS NOT NULL`).
#[async_trait::async_trait]
pub trait Database: Send + Sync {
    /// Round-trip a trivial connectivity check; backs the readiness probe.
    async fn ping(&self) -> DatabaseResult<()>;

    /// Insert a row and return it. Validation happens above this layer.
    async fn insert(&self, table: &str, data: &Value) -> DatabaseResult<Record>;

    /// Fetch a single live row by id.
    async fn get(&self, table: &str, id: Uuid) -> DatabaseResult<Option<Record>>;

    /// Filter, sort, and paginate (all carried in `query`).
    async fn list(&self, table: &str, query: &DbListQuery) -> DatabaseResult<Vec<Record>>;

    /// Bulk-fetch live rows by id. The returned `Vec` MAY be shorter than `ids`
    /// — missing or soft-deleted rows are dropped.
    async fn list_by_ids(&self, table: &str, ids: &[Uuid]) -> DatabaseResult<Vec<Record>>;

    /// Count rows: `None` counts every live row; `Some` counts rows matching the
    /// query's `filters` (ignoring its limit/offset/sort).
    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> DatabaseResult<i64>;

    /// Replace a live row's `data` wholesale.
    async fn update(&self, table: &str, id: Uuid, data: &Value) -> DatabaseResult<Option<Record>>;

    /// Soft-delete a live row (sets `deleted_at`). Returns whether a row changed.
    async fn delete(&self, table: &str, id: Uuid) -> DatabaseResult<bool>;

    /// Run a parameterized statement, returning each result row as a JSON object.
    /// The statement MUST project exactly one `jsonb` column per row — e.g.
    /// `SELECT to_jsonb(t) …` or `… RETURNING to_jsonb(t)`; deserialize via
    /// [`DatabaseExt::query_as`]. `params` bind positionally, never
    /// interpolated; identifiers from user input must go through
    /// [`crate::safe_table_name`].
    async fn execute(&self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>>;

    /// Begin a transaction; dropping the handle without [`Transaction::commit`]
    /// rolls back. Backends without transaction support return [`DatabaseError::Internal`].
    async fn begin(&self) -> DatabaseResult<Box<dyn Transaction>>;
}

/// A transaction handle obtained from [`Database::begin`]. Mirrors
/// [`Database::execute`], and is `Send` (held across `.await`) but not `Sync`.
#[async_trait::async_trait]
pub trait Transaction: Send {
    /// Same contract as [`Database::execute`], but inside this transaction.
    async fn execute(&mut self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>>;

    /// Commit the transaction. After this — or on drop without committing — the
    /// handle is spent and further calls return [`DatabaseError::Internal`].
    async fn commit(&mut self) -> DatabaseResult<()>;
}

/// Ergonomic, typed layer over [`Database::execute`]. Split out because a
/// generic method here would make the base trait not object-safe
/// (`Arc<dyn Database>` is handed to axum).
#[async_trait::async_trait]
pub trait DatabaseExt: Database {
    /// Run a statement and deserialize each (single-jsonb-column) row into
    /// `T`. A shape mismatch surfaces as [`DatabaseError::Internal`].
    async fn query_as<T: DeserializeOwned>(
        &self,
        sql: &str,
        params: &[Value],
    ) -> DatabaseResult<Vec<T>> {
        self.execute(sql, params)
            .await?
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<T>, _>>()
            .map_err(|e| DatabaseError::Internal(e.to_string()))
    }
}

impl<D: Database + ?Sized> DatabaseExt for D {}

/// Ergonomic, typed layer over [`Transaction::execute`] — the transaction-scoped
/// twin of [`DatabaseExt`], split out for the same object-safety reason.
#[async_trait::async_trait]
pub trait TransactionExt: Transaction {
    /// Run a statement and deserialize each (single-jsonb-column) row into `T`.
    async fn query_as<T: DeserializeOwned>(
        &mut self,
        sql: &str,
        params: &[Value],
    ) -> DatabaseResult<Vec<T>> {
        self.execute(sql, params)
            .await?
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<T>, _>>()
            .map_err(|e| DatabaseError::Internal(e.to_string()))
    }
}

impl<X: Transaction + ?Sized> TransactionExt for X {}
