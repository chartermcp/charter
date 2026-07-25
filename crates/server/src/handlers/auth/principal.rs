//! `Principal` extractor: resolves a request to an authenticated user via
//! either `Authorization: Bearer <api-key>` (preferred) or the signed session
//! cookie. Returns `401 UNAUTHENTICATED` when neither is present, and
//! `INVALID_CREDENTIALS` / `SESSION_EXPIRED` for specific failure modes.
//!
//! Ported from `crates/api/src/middleware/authenticate.rs`. The bearer/cookie
//! resolution mirrors [`crate::middleware::auth`], but this extractor hands the
//! full [`UserRow`] (and key/permission context) to the `/api/auth/*` handlers
//! that need the caller's identity — `whoami`, `change-password`, and the
//! api-key endpoints — rather than the middleware's `AuthUser { id }` shape.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Key, SignedCookieJar};
use chrono::Utc;
use db::auth::{SessionRow, UserRow};
use serde_json::Value;
use uuid::Uuid;

use crate::services::auth::AuthState;
use crate::services::auth::cache::CachedAuth;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::tokens;
use crate::state::AppState;

/// Cache TTL (seconds) for a non-expiring API key: how long a cache-miss lookup
/// stays valid before the next DB roundtrip.
const CACHE_FALLBACK_TTL_SECS: i64 = 60;

/// Whoever made the request, resolved from bearer-or-cookie.
///
/// Only `user()` is consumed by the current handlers; the rest is retained as
/// the canonical principal model for the (forthcoming) per-request
/// authorization layer.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum Principal {
    Session {
        user: UserRow,
        session: SessionRow,
    },
    ApiKey {
        user: UserRow,
        key_id: Uuid,
        /// Decoded `apikey.permissions` JSON. `None` means the key is
        /// unrestricted.
        permissions: Option<Value>,
    },
}

impl Principal {
    pub(crate) const fn user(&self) -> &UserRow {
        match self {
            Self::Session { user, .. } | Self::ApiKey { user, .. } => user,
        }
    }
}

impl FromRequestParts<AppState> for Principal {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AuthError> {
        let auth = state.auth();

        // ---- 1. Bearer (API key) ------------------------------------------
        if let Some(token) = bearer_token(&parts.headers) {
            return resolve_bearer(auth, &token).await;
        }

        // ---- 2. Signed cookie session -------------------------------------
        // `SignedCookieJar` pulls its `Key` via `FromRef<AppState>`.
        let jar = SignedCookieJar::<Key>::from_request_parts(parts, state)
            .await
            .map_err(|_| AuthError::Unauthenticated)?;

        if let Some(token) = cookies::read_session(&jar) {
            return resolve_cookie(auth, &token).await;
        }

        Err(AuthError::Unauthenticated)
    }
}

/// Extract a bearer token from the `Authorization` header. Accepts a `Bearer `
/// or `bearer ` prefix, trims whitespace, and returns `None` for a missing,
/// non-ASCII, or empty token.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let rest = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    let trimmed = rest.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

async fn resolve_bearer(auth: &AuthState, plaintext: &str) -> Result<Principal, AuthError> {
    let hashed = tokens::hash_api_key(plaintext);

    // Cache hit → no DB roundtrip.
    if let Some(cached) = auth.cache.get(&hashed).await
        && cached.expires_at > Utc::now()
    {
        return Ok(Principal::ApiKey {
            user: cached.user,
            key_id: cached.key_id,
            permissions: cached.permissions,
        });
    }

    // Cache miss → look up the row, hydrate the user, populate the cache.
    let Some(row) = auth.api_keys().find_by_hash(&hashed).await? else {
        return Err(AuthError::InvalidCredentials);
    };

    if let Some(expires_at) = row.expires_at
        && expires_at <= Utc::now()
    {
        return Err(AuthError::SessionExpired);
    }

    let Some(user) = auth.users().get(row.reference_id).await? else {
        return Err(AuthError::InvalidCredentials);
    };

    let permissions = row
        .permissions
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());

    let cache_until = row
        .expires_at
        .unwrap_or_else(|| Utc::now() + chrono::Duration::seconds(CACHE_FALLBACK_TTL_SECS));

    auth.cache
        .insert(
            hashed,
            CachedAuth {
                key_id: row.id,
                user: user.clone(),
                permissions: permissions.clone(),
                expires_at: cache_until,
            },
        )
        .await;

    // Bump `last_request` + `request_count` inline; errors are swallowed — it's
    // a usage counter, not part of the auth decision.
    drop(auth.api_keys().touch(row.id).await);

    Ok(Principal::ApiKey {
        user,
        key_id: row.id,
        permissions,
    })
}

async fn resolve_cookie(auth: &AuthState, token: &str) -> Result<Principal, AuthError> {
    let Some(session) = auth.sessions().find_by_token(token).await? else {
        return Err(AuthError::SessionExpired);
    };

    if session.expires_at <= Utc::now() {
        // Best-effort cleanup.
        drop(auth.sessions().delete(session.id).await);
        return Err(AuthError::SessionExpired);
    }

    let Some(user) = auth.users().get(session.user_id).await? else {
        return Err(AuthError::Unauthenticated);
    };

    Ok(Principal::Session { user, session })
}
