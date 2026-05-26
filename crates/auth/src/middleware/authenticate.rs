//! `Principal` extractor: resolves a request to an authenticated user via
//! either `Authorization: Bearer <api-key>` (preferred) or the signed session
//! cookie. Returns 401 `UNAUTHENTICATED` when neither is present, and
//! `INVALID_CREDENTIALS` / `SESSION_EXPIRED` for specific failure modes.
//!
//! Wrap with axum's `Option<Principal>` for routes that allow anonymous
//! access — `Option` converts the extractor's rejection into `None` without
//! touching the response.

use std::time::Duration;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_extra::extract::cookie::SignedCookieJar;
use chrono::Utc;
use db::auth::{SessionRow, UserRow};
use serde_json::Value;
use uuid::Uuid;

use crate::cache::CachedAuth;
use crate::cookies;
use crate::error::AuthError;
use crate::state::AuthState;
use crate::tokens;

/// Whoever made the request, resolved from bearer-or-cookie.
#[derive(Debug, Clone)]
pub enum Principal {
    Session {
        user: UserRow,
        session: SessionRow,
    },
    ApiKey {
        user: UserRow,
        key_id: Uuid,
        /// Decoded `apikey.permissions` JSON (Better Auth stores it as a text
        /// column). `None` means the key is unrestricted.
        permissions: Option<Value>,
    },
}

impl Principal {
    pub const fn user(&self) -> &UserRow {
        match self {
            Self::Session { user, .. } | Self::ApiKey { user, .. } => user,
        }
    }
}

impl FromRequestParts<AuthState> for Principal {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &AuthState) -> Result<Self, AuthError> {
        // ---- 1. Bearer (API key) ------------------------------------------
        if let Some(token) = bearer_token(parts) {
            return resolve_bearer(state, &token).await;
        }

        // ---- 2. Signed cookie session -------------------------------------
        let jar =
            SignedCookieJar::<axum_extra::extract::cookie::Key>::from_request_parts(parts, state)
                .await
                .map_err(|_| AuthError::Unauthenticated)?;

        if let Some(token) = cookies::read_session(&jar) {
            return resolve_cookie(state, &token).await;
        }

        Err(AuthError::Unauthenticated)
    }
}

fn bearer_token(parts: &Parts) -> Option<String> {
    let header = parts.headers.get(axum::http::header::AUTHORIZATION)?;
    let value = header.to_str().ok()?;
    let rest = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    let trimmed = rest.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

async fn resolve_bearer(state: &AuthState, plaintext: &str) -> Result<Principal, AuthError> {
    let hashed = tokens::hash_api_key(plaintext);
    let hash_prefix: String = hashed.chars().take(8).collect();

    // Cache hit → no DB roundtrip.
    if let Some(cached) = state.cache.get(&hashed).await
        && cached.expires_at > Utc::now()
    {
        tracing::debug!(
            auth.kind = "api_key",
            auth.source = "cache",
            auth.hash_prefix = %hash_prefix,
            auth.key_id = %cached.key_id,
            auth.user_id = %cached.user.id,
            "bearer resolved from cache",
        );
        return Ok(Principal::ApiKey {
            user: cached.user,
            key_id: cached.key_id,
            permissions: cached.permissions,
        });
    }

    // Cache miss → look up the row, hydrate the user, populate the cache.
    let Some(row) = state.api_keys().find_by_hash(&hashed).await? else {
        tracing::warn!(
            auth.kind = "api_key",
            auth.outcome = "not_found",
            auth.hash_prefix = %hash_prefix,
            "bearer token did not match any api_keys row \
             (note: session tokens are not api keys — they go via the signed cookie)",
        );
        return Err(AuthError::InvalidCredentials);
    };

    if let Some(expires_at) = row.expires_at
        && expires_at <= Utc::now()
    {
        tracing::warn!(
            auth.kind = "api_key",
            auth.outcome = "expired",
            auth.key_id = %row.id,
            auth.expires_at = %expires_at,
            "bearer api key is past its expires_at",
        );
        return Err(AuthError::SessionExpired);
    }

    let Some(user) = state.users().get(row.reference_id).await? else {
        tracing::warn!(
            auth.kind = "api_key",
            auth.outcome = "user_missing",
            auth.key_id = %row.id,
            auth.user_id = %row.reference_id,
            "api key references a user that no longer exists",
        );
        return Err(AuthError::InvalidCredentials);
    };

    let permissions = row
        .permissions
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());

    let cache_until = row.expires_at.unwrap_or_else(|| {
        // 60 seconds always fits in `chrono::Duration` (it only fails for
        // astronomically large values).
        #[allow(clippy::expect_used)]
        let fallback = chrono::Duration::from_std(Duration::from_secs(60))
            .expect("60 seconds fits in chrono::Duration");
        Utc::now() + fallback
    });

    state
        .cache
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

    // Bump `lastRequest` + `requestCount` inline. The cost is one indexed
    // UPDATE on cache miss only (every ~60 s per token), so we don't bother
    // spawning. Errors are intentionally swallowed — it's a usage counter.
    drop(state.api_keys().touch(row.id).await);

    tracing::debug!(
        auth.kind = "api_key",
        auth.source = "db",
        auth.key_id = %row.id,
        auth.user_id = %user.id,
        "bearer resolved from db (cache populated)",
    );

    Ok(Principal::ApiKey {
        user,
        key_id: row.id,
        permissions,
    })
}

async fn resolve_cookie(state: &AuthState, token: &str) -> Result<Principal, AuthError> {
    let Some(session) = state.sessions().find_by_token(token).await? else {
        tracing::warn!(
            auth.kind = "session",
            auth.outcome = "not_found",
            "signed-cookie session token did not match any session row",
        );
        return Err(AuthError::SessionExpired);
    };

    if session.expires_at <= Utc::now() {
        tracing::warn!(
            auth.kind = "session",
            auth.outcome = "expired",
            auth.session_id = %session.id,
            auth.user_id = %session.user_id,
            auth.expires_at = %session.expires_at,
            "session token is past its expires_at",
        );
        // Best-effort cleanup.
        drop(state.sessions().delete(session.id).await);
        return Err(AuthError::SessionExpired);
    }

    let Some(user) = state.users().get(session.user_id).await? else {
        tracing::warn!(
            auth.kind = "session",
            auth.outcome = "user_missing",
            auth.session_id = %session.id,
            auth.user_id = %session.user_id,
            "session references a user that no longer exists",
        );
        return Err(AuthError::Unauthenticated);
    };

    tracing::debug!(
        auth.kind = "session",
        auth.session_id = %session.id,
        auth.user_id = %user.id,
        "session resolved",
    );

    Ok(Principal::Session { user, session })
}

