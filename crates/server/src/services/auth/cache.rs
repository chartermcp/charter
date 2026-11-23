//! In-process bearer-token verification cache. `resolve_bearer` re-reads the
//! key on every hit so a disable or revoke from another process sticks
//! immediately, and re-reads the user so a ban does too.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use kernel::db::auth::UserRow;
use moka::future::Cache;
use moka::notification::RemovalCause;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(60);
const MAX_CAPACITY: u64 = 10_000;

/// Cached snapshot of an authenticated bearer call.
#[derive(Debug, Clone)]
pub(crate) struct CachedAuth {
    pub(crate) key_id: Uuid,
    pub(crate) user: UserRow,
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
    by_user_id: Arc<Mutex<HashMap<Uuid, HashSet<Uuid>>>>,
}

fn prune_user_key(by_user_id: &Mutex<HashMap<Uuid, HashSet<Uuid>>>, user_id: Uuid, key_id: Uuid) {
    let mut index = by_user_id
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(keys) = index.get_mut(&user_id) {
        keys.remove(&key_id);
        if keys.is_empty() {
            index.remove(&user_id);
        }
    }
}

fn prune_key_from_all_users(by_user_id: &Mutex<HashMap<Uuid, HashSet<Uuid>>>, key_id: Uuid) {
    let mut index = by_user_id
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    index.retain(|_, keys| {
        keys.remove(&key_id);
        !keys.is_empty()
    });
}

impl AuthCache {
    pub(crate) fn new() -> Self {
        let by_user_id = Arc::new(Mutex::new(HashMap::new()));
        let by_hash_listener_index = Arc::clone(&by_user_id);
        let by_key_id_listener_index = Arc::clone(&by_user_id);

        let by_hash = Cache::builder()
            .max_capacity(MAX_CAPACITY)
            .time_to_live(TTL)
            .eviction_listener(move |_hash, value: CachedAuth, _cause: RemovalCause| {
                prune_user_key(by_hash_listener_index.as_ref(), value.user.id, value.key_id);
            })
            .build();
        let by_key_id = Cache::builder()
            .max_capacity(MAX_CAPACITY)
            .time_to_live(TTL)
            .eviction_listener(move |key_id, _hash: String, _cause: RemovalCause| {
                prune_key_from_all_users(by_key_id_listener_index.as_ref(), *key_id);
            })
            .build();

        Self {
            inner: Arc::new(Inner {
                by_hash,
                by_key_id,
                by_user_id,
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
        self.user_key_index()
            .entry(value.user.id)
            .or_default()
            .insert(value.key_id);
        self.inner
            .by_key_id
            .insert(value.key_id, hashed_token.clone())
            .await;
        self.inner.by_hash.insert(hashed_token, value).await;
    }

    /// Evict by `metadata_api_keys.id` so a revoked key stops authenticating
    /// immediately rather than up to 60s later.
    pub(crate) async fn invalidate_by_key_id(&self, key_id: Uuid) {
        let user_id = if let Some(hash) = self.inner.by_key_id.get(&key_id).await {
            let user_id = self
                .inner
                .by_hash
                .get(&hash)
                .await
                .map(|cached| cached.user.id);
            self.inner.by_hash.invalidate(&hash).await;
            self.inner.by_key_id.invalidate(&key_id).await;
            user_id
        } else {
            None
        };
        if let Some(user_id) = user_id {
            prune_user_key(self.inner.by_user_id.as_ref(), user_id, key_id);
        } else {
            prune_key_from_all_users(self.inner.by_user_id.as_ref(), key_id);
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
