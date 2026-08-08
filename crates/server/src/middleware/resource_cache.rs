//! In-process cache for resolved resource metadata (`db::ResourceWithRelations`).
//!
//! Mirrors `crate::services::auth::cache::AuthCache`: a small moka [`Cache`]
//! with a TTL plus explicit invalidation, fronting the three sequential
//! queries `db::Resources::find` used to run on every dynamic
//! `/v1/{resource}` request.
//!
//! Keyed by the exact `{resource}` path segment `resource_context` passes to
//! `find` (name or UUID — `find` resolves either), so the same resource can
//! live under two keys; that's why mutation handlers evict the whole cache
//! rather than by name.
//!
//! The registry CRUD handlers call [`ResourceCache::invalidate_all`] after
//! every successful mutation. Two other paths mutate the same tables without
//! going through those handlers — YAML config import (`crates/config::import`)
//! and the MCP tool surface (`crates/mcp_server::DatabaseService`), both of
//! which write directly against the registry — so for those the 60s TTL is
//! the sole staleness backstop. Both are read-heavy admin/tooling paths, so
//! that bounded staleness is an acceptable trade.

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
