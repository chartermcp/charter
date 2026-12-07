//! The backend-agnostic [`Database`] port: the DML surface HTTP handlers depend
//! on instead of a concrete client.
//!
//! Implemented by [`crate::db::Postgres`].

use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use crate::db::{DatabaseError, DatabaseResult, DbFilter, DbListQuery, DbRead, ReadPage, ReadRow, Record};

/// DML surface over tables in the standard shape, agnostic to the backing store.
///
/// Richer Postgres-only operations (jsonb containment search, restore, hard
/// delete) stay off the port as inherent methods on the concrete client. All
/// read/update/delete operations skip soft-deleted rows (`deleted_at IS NOT NULL`).
///
/// Every id-addressed method takes a `scope`: extra predicates added to the
/// statement's `WHERE`, so a caller can only reach rows its permission already
/// lets it read. Pass `&[]` to mean "no row-level restriction"; it is spelled
/// out at each call site so skipping the scope is a visible decision.
#[async_trait::async_trait]
pub trait Database: Send + Sync {
    /// Round-trip a trivial connectivity check; backs the readiness probe.
    async fn ping(&self) -> DatabaseResult<()>;

    /// Insert a row and return it. Validation happens above this layer.
    async fn insert(&self, table: &str, data: &Value) -> DatabaseResult<Record>;

    /// Fetch a single live row by id, or `None` if `scope` excludes it.
    async fn get(&self, table: &str, id: Uuid, scope: &[DbFilter]) -> DatabaseResult<Option<Record>>;

    /// Filter, sort, and paginate (all carried in `query`).
    async fn list(&self, table: &str, query: &DbListQuery) -> DatabaseResult<Vec<Record>>;

    /// Bulk-fetch live rows by id. The returned `Vec` MAY be shorter than `ids`
    /// — missing, soft-deleted, and out-of-scope rows are dropped.
    async fn list_by_ids(&self, table: &str, ids: &[Uuid], scope: &[DbFilter]) -> DatabaseResult<Vec<Record>>;

    /// Count rows: `None` counts every live row; `Some` counts rows matching the
    /// query's `filters` (ignoring its limit/offset/sort).
    async fn count(&self, table: &str, filter: Option<&DbListQuery>) -> DatabaseResult<i64>;

    /// One statement for a resource list or show: filters, sort, paging, sparse
    /// fields, include joins, and (for a list) the unpaged total.
    ///
    /// Postgres overrides this with a single statement. The default serves a
    /// read that has no includes by calling [`Self::list`] or [`Self::get`],
    /// so a test double does not have to build SQL. Includes still require the
    /// override: a join cannot be faked from those methods.
    async fn read(&self, table: &str, query: &DbRead) -> DatabaseResult<ReadPage> {
        if !query.includes.is_empty() {
            return Err(DatabaseError::Internal(
                "resource reads with includes are not implemented for this database".to_owned(),
            ));
        }
        if query.with_total {
            let list_query = DbListQuery {
                filters: query.filters.clone(),
                sort: query.sort.clone(),
                limit: query.limit,
                offset: query.offset,
            };
            let rows = self.list(table, &list_query).await?;
            let total = self.count(table, Some(&list_query)).await?;
            return Ok(ReadPage {
                rows: rows
                    .into_iter()
                    .map(|record| ReadRow {
                        record,
                        included: Vec::new(),
                    })
                    .collect(),
                total,
            });
        }
        let Some(id) = query.id else {
            return Err(DatabaseError::Internal("show read is missing an id".to_owned()));
        };
        let rows = self
            .get(table, id, &query.filters)
            .await?
            .into_iter()
            .map(|record| ReadRow {
                record,
                included: Vec::new(),
            })
            .collect::<Vec<_>>();
        let total = i64::try_from(rows.len()).unwrap_or(i64::MAX);
        Ok(ReadPage { rows, total })
    }

    /// Replace a live row's `data` wholesale. `None` when no live row in
    /// `scope` has that id.
    async fn update(&self, table: &str, id: Uuid, data: &Value, scope: &[DbFilter]) -> DatabaseResult<Option<Record>>;

    /// Soft-delete a live row (sets `deleted_at`). Returns whether a row changed.
    async fn delete(&self, table: &str, id: Uuid, scope: &[DbFilter]) -> DatabaseResult<bool>;

    /// Whether a not-yet-stored `data` blob would satisfy `scope`, evaluated by
    /// the same predicates the read path uses. Lets a write be refused before
    /// it lands rather than written and undone.
    async fn scope_admits(&self, candidate: &Value, scope: &[DbFilter]) -> DatabaseResult<bool>;

    /// Index of the first candidate `scope` would exclude, or `None` when every
    /// one is admitted — the bulk form of [`Database::scope_admits`], for a
    /// staged import that must be refused whole.
    ///
    /// The default walks `scope_admits` one candidate at a time; a backend that
    /// can check a batch in one statement should override it.
    async fn scope_rejects_any(&self, candidates: &[Value], scope: &[DbFilter]) -> DatabaseResult<Option<usize>> {
        for (index, candidate) in candidates.iter().enumerate() {
            if !self.scope_admits(candidate, scope).await? {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    /// Run a parameterized statement, returning each result row as one JSON
    /// value (object or scalar). Statements typically project a single `jsonb`
    /// column (`SELECT to_jsonb(t) …`). Deserialize via [`DatabaseExt::query_as`].
    /// `params` bind positionally, never interpolated; identifiers from user
    /// input must go through [`crate::db::safe_table_name`].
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

    /// `SELECT … FOR UPDATE` a live row that still matches `scope`. Default
    /// backends without a scoped lock return [`DatabaseError::Internal`].
    async fn lock_live_scoped(&mut self, table: &str, id: Uuid, scope: &[DbFilter]) -> DatabaseResult<bool> {
        let _ = (table, id, scope);
        Err(DatabaseError::Internal(
            "scoped row lock is not supported by this backend".to_owned(),
        ))
    }

    /// Soft-delete a live row that still matches `scope`. Default backends
    /// without a scoped delete return [`DatabaseError::Internal`].
    async fn soft_delete_scoped(&mut self, table: &str, id: Uuid, scope: &[DbFilter]) -> DatabaseResult<bool> {
        let _ = (table, id, scope);
        Err(DatabaseError::Internal(
            "scoped soft-delete is not supported by this backend".to_owned(),
        ))
    }
}

/// Ergonomic, typed layer over [`Database::execute`]. Split out because a
/// generic method here would make the base trait not object-safe
/// (`Arc<dyn Database>` is handed to axum).
#[async_trait::async_trait]
pub trait DatabaseExt: Database {
    /// Run a statement and deserialize each (single-jsonb-column) row into
    /// `T`. A shape mismatch surfaces as [`DatabaseError::Internal`].
    async fn query_as<T: DeserializeOwned>(&self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<T>> {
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
    async fn query_as<T: DeserializeOwned>(&mut self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<T>> {
        self.execute(sql, params)
            .await?
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<T>, _>>()
            .map_err(|e| DatabaseError::Internal(e.to_string()))
    }
}

impl<X: Transaction + ?Sized> TransactionExt for X {}
