//! In-process bearer-token verification cache: one DB read on miss, zero on
//! hit within the 60s window. Tracks two paths — hashed token → cached
//! principal (the primary lookup), and `key_id` → hashed token (lets a
//! revoked key be invalidated by row id without ever seeing the plaintext).

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use moka::future::Cache;
use uuid::Uuid;

use crate::handlers::auth::principal::KeyOwner;

const TTL: Duration = Duration::from_secs(60);
const MAX_CAPACITY: u64 = 10_000;

/// Cached snapshot of an authenticated bearer call.
///
/// Stores the fully resolved [`KeyOwner`] (not just its id) so the middleware
/// avoids a second DB read inside the TTL window. The 60s ceiling is also what
/// bounds how long a disabled service account keeps working.
#[derive(Debug, Clone)]
pub(crate) struct CachedAuth {
    pub(crate) key_id: Uuid,
    pub(crate) owner: KeyOwner,
    /// Earliest of (`api_keys.expires_at`, now+TTL).
    pub(crate) expires_at: DateTime<Utc>,
}

#[derive(Clone)]
pub(crate) struct AuthCache {
    inner: Arc<Inner>,
}

struct Inner {
    by_hash: Cache<String, CachedAuth>,
    /// Lets `invalidate_by_key_id` evict without needing the plaintext.
    by_key_id: Cache<Uuid, String>,
}

impl AuthCache {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                by_hash: Cache::builder()
                    .max_capacity(MAX_CAPACITY)
                    .time_to_live(TTL)
                    .build(),
                by_key_id: Cache::builder()
                    .max_capacity(MAX_CAPACITY)
                    .time_to_live(TTL)
                    .build(),
            }),
        }
    }

    pub(crate) async fn get(&self, hashed_token: &str) -> Option<CachedAuth> {
        self.inner.by_hash.get(hashed_token).await
    }

    pub(crate) async fn insert(&self, hashed_token: String, value: CachedAuth) {
        self.inner
            .by_key_id
            .insert(value.key_id, hashed_token.clone())
            .await;
        self.inner.by_hash.insert(hashed_token, value).await;
    }

    /// Evict by `metadata_api_keys.id` so a revoked key stops authenticating
    /// immediately rather than up to 60s later.
    pub(crate) async fn invalidate_by_key_id(&self, key_id: Uuid) {
        if let Some(hash) = self.inner.by_key_id.get(&key_id).await {
            self.inner.by_hash.invalidate(&hash).await;
            self.inner.by_key_id.invalidate(&key_id).await;
        }
    }
}

impl Default for AuthCache {
    fn default() -> Self {
        Self::new()
    }
}
