//! Caches resolved resource metadata, saving three queries on every
//! `/v1/{resource}` request.
//!
//! A resource can be cached under both its name and its id, so mutations clear
//! the whole cache rather than a single key. The MCP schema tools bypass the
//! handlers, so they clear it through `DatabaseService::on_schema_change`.
//! CLI `config import` runs in another process, where the TTL is the usual
//! freshness bound; a request that hits a dropped table (`42P01`) also clears
//! the cache so the next lookup re-reads the registry instead of returning 500.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use database::db::ResourceWithRelations;
use moka::future::Cache;

/// Matches `AuthCache`'s TTL.
const TTL: Duration = Duration::from_secs(60);

/// Resource registries are bounded by how many distinct resources an
/// operator defines, nowhere near `AuthCache`'s API-key cardinality.
const MAX_CAPACITY: u64 = 1_000;

/// In-process cache of `resource_context`'s `database::db::Resources::find` result,
/// keyed by the `{resource}` path segment (see module doc). Cheap to clone.
#[derive(Clone)]
pub(crate) struct ResourceCache {
    inner: Arc<Inner>,
}

struct Inner {
    /// resource name (or, in principle, id — see module doc) → loaded
    /// resource + fields + permissions.
    by_key: Cache<String, ResourceWithRelations>,
}

/// Outcome of a [`ResourceCache::get_or_fetch`] miss: distinguishes a
/// genuine "no such resource" from a lookup failure, so a caller coalesced
/// onto another in-flight caller's `find` (not just the one that ran it)
/// still gets an accurate 404-vs-500 signal.
#[derive(Debug, thiserror::Error)]
pub(crate) enum LookupError {
    #[error("resource not found")]
    NotFound,
    #[error(transparent)]
    Db(#[from] database::db::Error),
}

impl ResourceCache {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                by_key: Cache::builder().max_capacity(MAX_CAPACITY).time_to_live(TTL).build(),
            }),
        }
    }

    /// Read-through lookup: a cache hit returns immediately; a miss runs
    /// `find` and populates the cache. Concurrent misses on the same key are
    /// coalesced into a single `find` call (moka's `try_get_with`), so an
    /// expiring 60s TTL no longer lets every in-flight request re-run the
    /// same 3-query lookup. Negative results (`find` returning `Ok(None)`)
    /// and lookup failures are deliberately never cached, so a just-created
    /// resource is found on the next request rather than waiting out the
    /// TTL.
    pub(crate) async fn get_or_fetch<F>(&self, key: String, find: F) -> Result<ResourceWithRelations, Arc<LookupError>>
    where
        F: Future<Output = database::db::Result<Option<ResourceWithRelations>>>,
    {
        self.inner
            .by_key
            .try_get_with(key, async move {
                match find.await {
                    Ok(Some(found)) => Ok(found),
                    Ok(None) => Err(LookupError::NotFound),
                    Err(err) => Err(LookupError::Db(err)),
                }
            })
            .await
    }

    /// Evict every cached entry. Not `async`: moka's `invalidate_all` only
    /// bumps a generation counter; eviction happens lazily on next access.
    pub(crate) fn invalidate_all(&self) {
        self.inner.by_key.invalidate_all();
    }
}

impl Default for ResourceCache {
    fn default() -> Self {
        Self::new()
    }
}
