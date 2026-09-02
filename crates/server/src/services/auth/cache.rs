//! In-process bearer-token verification cache: one DB read on miss, zero on
//! hit within the 60s window. Tracks two paths — hashed token → cached
//! principal (the primary lookup), and `key_id` → hashed token (lets a
//! revoked key be invalidated by row id without ever seeing the plaintext).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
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

/// Indexes keyed by hash, key id, and user id.
#[expect(clippy::struct_field_names)]
struct Inner {
    by_hash: Cache<String, CachedAuth>,
    /// Lets `invalidate_by_key_id` evict without needing the plaintext.
    by_key_id: Cache<Uuid, String>,
    /// Lets `invalidate_by_user_id` evict every cached key owned by a banned
    /// user without waiting for the TTL. Not a moka cache: we need to mutate
    /// the set of key ids per user, which moka values don't support in place.
    by_user_id: Mutex<HashMap<Uuid, HashSet<Uuid>>>,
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
                by_user_id: Mutex::new(HashMap::new()),
            }),
        }
    }

    fn user_key_index(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, HashSet<Uuid>>> {
        self.inner
            .by_user_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) async fn get(&self, hashed_token: &str) -> Option<CachedAuth> {
        self.inner.by_hash.get(hashed_token).await
    }

    pub(crate) async fn insert(&self, hashed_token: String, value: CachedAuth) {
        if let KeyOwner::User(user) = &value.owner {
            self.user_key_index()
                .entry(user.id)
                .or_default()
                .insert(value.key_id);
        }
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

    /// Evict every cached bearer entry owned by `user_id` so a ban takes
    /// effect immediately rather than up to 60s later.
    pub(crate) async fn invalidate_by_user_id(&self, user_id: Uuid) {
        let key_ids = self.user_key_index().remove(&user_id).unwrap_or_default();
        for key_id in key_ids {
            self.invalidate_by_key_id(key_id).await;
        }
    }
}

impl Default for AuthCache {
    fn default() -> Self {
        Self::new()
    }
}
