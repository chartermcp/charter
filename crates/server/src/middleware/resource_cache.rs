//! Caches resolved resource metadata, saving three queries on every
//! `/v1/{resource}` request.
//!
//! A resource can be cached under both its name and its id, so mutations clear
//! the whole cache rather than a single key. Config import and the MCP tools
//! write to the registry without going through the handlers that clear it, so
//! there the TTL is the only thing keeping entries fresh.

use std::sync::Arc;
use std::time::Duration;

use db::ResourceWithRelations;
use moka::future::Cache;

/// Matches `AuthCache`'s TTL.
const TTL: Duration = Duration::from_secs(60);

/// Resource registries are bounded by how many distinct resources an
/// operator defines, nowhere near `AuthCache`'s API-key cardinality.
const MAX_CAPACITY: u64 = 1_000;

/// In-process cache of `resource_context`'s `db::Resources::find` result,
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

impl ResourceCache {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                by_key: Cache::builder()
                    .max_capacity(MAX_CAPACITY)
                    .time_to_live(TTL)
                    .build(),
            }),
        }
    }

    /// Look up a cached entry. `None` means "miss"; the caller falls back to
    /// `db::Resources::find` and calls [`Self::insert`]. Negative results are
    /// deliberately never cached, so a just-created resource is found on the
    /// next request rather than waiting out the TTL.
    pub(crate) async fn get(&self, key: &str) -> Option<ResourceWithRelations> {
        self.inner.by_key.get(key).await
    }

    /// Populate the cache after a miss.
    pub(crate) async fn insert(&self, key: String, value: ResourceWithRelations) {
        self.inner.by_key.insert(key, value).await;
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
