//! In-process bearer-token verification cache.
//!
//! Replaces the LRU+TTL `Map<string, CachedAuth>` in the Deno
//! `src/middleware/authentication.ts`. Every authenticated bearer request
//! pays one `argon2`-free DB read on the miss, and zero DB work on the hit
//! (within the 60 s window).
//!
//! Two lookup paths are tracked:
//! - **primary**: hashed token → cached principal (this is what the bearer
//!   middleware reads).
//! - **secondary**: `key_id` (UUID of the `apikey` row) → its hashed token,
//!   so we can invalidate by row id when an admin / the user revokes the
//!   key via the API without ever seeing the plaintext.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use db::auth::UserRow;
use moka::future::Cache;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(60);
const MAX_CAPACITY: u64 = 10_000;

/// Cached snapshot of an authenticated bearer call. We deliberately store the
/// resolved `UserRow` (not just `user_id`) so the middleware can answer
/// `whoami` without a second DB read inside the TTL window.
#[derive(Debug, Clone)]
pub(crate) struct CachedAuth {
    pub(crate) key_id: Uuid,
    pub(crate) user: UserRow,
    /// Decoded permissions JSON from `apikey.permissions`, or `None` for
    /// admin/unrestricted keys.
    pub(crate) permissions: Option<serde_json::Value>,
    /// Earliest of (apikey.expiresAt, now+TTL); the middleware short-circuits
    /// when current time is past this.
    pub(crate) expires_at: DateTime<Utc>,
}

#[derive(Clone)]
pub(crate) struct AuthCache {
    inner: Arc<Inner>,
}

struct Inner {
    /// `hashed_token` → `CachedAuth`
    by_hash: Cache<String, CachedAuth>,
    /// `key_id` (apikey.id) → `hashed_token`; lets `invalidate_by_key_id` evict
    /// without needing the plaintext.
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

    /// Evict by `apikey.id`. Used by the api-key DELETE handler so a revoked
    /// key stops authenticating immediately rather than ≤ 60 s later.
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
