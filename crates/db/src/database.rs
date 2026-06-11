//! The backend-agnostic [`Database`] port: the DML surface HTTP handlers depend
//! on instead of a concrete client.
//!
//! Implemented by [`crate::Postgres`] (sqlx, native) and — under the `cloudflare`
//! feature — [`crate::Cloudflare`] (tokio-postgres over `worker::Socket`). The
//! trait and its row/error types compile for `wasm32-unknown-unknown` with no
//! sqlx, so the Cloudflare Worker backend can satisfy the same contract.

use serde::de::DeserializeOwned;
use serde_json::Value;
use shared::query::DbListQuery;
use uuid::Uuid;

use crate::{DatabaseError, DatabaseResult, Record};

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

/// Like [`MaybeSendSync`], but `Send`-only on native.
///
/// A [`Transaction`] handle is created and consumed within a single request and
/// never shared by reference across threads, so it needs `Send` (it's held across
/// `.await` on axum's multi-threaded runtime) but not `Sync`. `sqlx::Transaction`
/// is `Send` but not reliably `Sync`, so it can't satisfy `MaybeSendSync`. Because
/// `Send` is a supertrait here, `dyn Transaction` is itself `Send` on native.
#[cfg(not(feature = "cloudflare"))]
pub trait MaybeSend: Send {}
#[cfg(not(feature = "cloudflare"))]
impl<T: Send + ?Sized> MaybeSend for T {}

#[cfg(feature = "cloudflare")]
pub trait MaybeSend {}
#[cfg(feature = "cloudflare")]
impl<T: ?Sized> MaybeSend for T {}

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
    async fn update(&self, table: &str, id: Uuid, data: &Value) -> DatabaseResult<Option<Record>>;

    /// Soft-delete a live row (sets `deleted_at`). Returns whether a row changed.
    async fn delete(&self, table: &str, id: Uuid) -> DatabaseResult<bool>;

    /// Run a parameterized statement, returning each result row as a JSON object.
    ///
    /// The statement MUST project exactly one `jsonb` column per row — e.g.
    /// `SELECT to_jsonb(t) FROM t WHERE id = $1::uuid`, or `… RETURNING to_jsonb(t)`
    /// for writes. Reading a single jsonb column keeps the port free of per-column
    /// type dispatch and behaves identically on both backends; callers deserialize
    /// the rows into their own types (see [`DatabaseExt::query_as`]).
    ///
    /// `params` are bound positionally (`$1`, `$2`, …) and never interpolated, so
    /// callers can't inject SQL through bound values. Each [`Value`] is bound as the
    /// native Postgres type matching its JSON kind (string→text, number→int/float,
    /// bool→bool, null→NULL, array/object→jsonb); columns whose type isn't one of
    /// those — uuid, timestamptz — take an explicit cast in the SQL (`$1::uuid`).
    /// Identifiers built from user input must still be passed through
    /// [`crate::safe_table_name`] by the caller.
    async fn execute(&self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>>;

    /// Begin a transaction, returning a handle that runs statements atomically
    /// until [`Transaction::commit`]. Dropping the handle without committing rolls
    /// back. Backends without transaction support return [`DatabaseError::Backend`].
    async fn begin(&self) -> DatabaseResult<Box<dyn Transaction>>;
}

/// A transaction handle obtained from [`Database::begin`].
///
/// Mirrors [`Database::execute`] so callers can run parameterized statements
/// atomically without naming the backend's transaction type — keeping the port
/// object-safe and wasm-safe. Typed reads go through [`TransactionExt::query_as`].
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
pub trait Transaction: MaybeSend {
    /// Same contract as [`Database::execute`], but inside this transaction.
    async fn execute(&mut self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>>;

    /// Commit the transaction. After this — or on drop without committing — the
    /// handle is spent and further calls return [`DatabaseError::Backend`].
    async fn commit(&mut self) -> DatabaseResult<()>;
}

/// Ergonomic, typed layer over [`Database::execute`].
///
/// Kept separate from [`Database`] because its generic method would make the base
/// trait not object-safe (and `Arc<dyn Database>` is handed to axum). The blanket
/// impl below means `query_as` is callable on any `Database` — including
/// `dyn Database` — while the dynamic dispatch stays on the non-generic `execute`.
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
pub trait DatabaseExt: Database {
    /// Run a statement and deserialize each (single-jsonb-column) row into `T`.
    ///
    /// A deserialization failure surfaces as [`DatabaseError::Backend`] — it means
    /// the projected row shape didn't match `T`, which is a query/programming bug,
    /// not a database fault.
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
            .map_err(|e| DatabaseError::Backend(e.to_string()))
    }
}

impl<D: Database + ?Sized> DatabaseExt for D {}

/// Ergonomic, typed layer over [`Transaction::execute`] — the transaction-scoped
/// twin of [`DatabaseExt`].
///
/// Split out for the same object-safety reason: its generic method would
/// otherwise make [`Transaction`] not object-safe.
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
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
            .map_err(|e| DatabaseError::Backend(e.to_string()))
    }
}

impl<X: Transaction + ?Sized> TransactionExt for X {}
