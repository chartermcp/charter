//! Works out who is making a request, from an API key in the `Authorization`
//! header or from the session cookie.
//!
//! Every credential resolves to a `metadata_users` row: a machine identity is
//! just a user with no way to sign in.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Key, SignedCookieJar};
use chrono::Utc;
use kernel::db::auth::{SessionRow, UserRow};
use uuid::Uuid;

use crate::http::bearer_token;
use crate::services::auth::AuthState;
use crate::services::auth::cache::CachedAuth;
use crate::services::auth::cookies;
use crate::services::auth::error::AuthError;
use crate::services::auth::tokens;
use crate::state::AppState;

/// Cache TTL (seconds) for a non-expiring API key.
const CACHE_FALLBACK_TTL_SECS: i64 = 60;

/// Whoever made the request.
#[derive(Debug, Clone)]
pub(crate) enum Principal {
    Session {
        user: UserRow,
        #[expect(dead_code)] // Carried for handlers that revoke the current session.
        session: SessionRow,
    },
    ApiKey {
        user: UserRow,
    },
}

impl Principal {
    /// The user behind the credential, whichever kind it is.
    pub(crate) const fn user(&self) -> &UserRow {
        match self {
            Self::Session { user, .. } | Self::ApiKey { user } => user,
        }
    }

    /// The role matched against `metadata_permissions.role`. `None` means no role at
    /// all, which gets no permissions rather than a default set.
    pub(crate) fn role(&self) -> Option<&str> {
        self.user().role.as_deref()
    }

    /// The acting user's id. Permission filters on `claim: "id"` read this.
    pub(crate) const fn user_id(&self) -> Uuid {
        self.user().id
    }

    /// Display label for audit records.
    pub(crate) fn label(&self) -> &str {
        &self.user().name
    }
}

impl kernel::registry::authz::Claims for Principal {
    /// `id` is the acting user; anything else is unknown and fails closed.
    fn resolve(&self, claim: &str) -> Option<serde_json::Value> {
        match claim {
            "id" => Some(serde_json::Value::String(self.user_id().to_string())),
            other => {
                tracing::warn!(claim = other, "unknown permission claim — failing closed");
                None
            }
        }
    }
}

/// Resolve a principal from request headers, the same way a `/v1` request does.
pub(crate) async fn principal_from_headers(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Principal, AuthError> {
    let mut request = axum::http::Request::new(());
    *request.headers_mut() = headers.clone();
    let (mut parts, ()) = request.into_parts();
    Principal::from_request_parts(&mut parts, state).await
}

impl FromRequestParts<AppState> for Principal {
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AuthError> {
        let auth = state.auth();

        if let Some(token) = bearer_token::parse(&parts.headers) {
            return resolve_bearer(auth, &token).await;
        }

        // `SignedCookieJar` pulls its `Key` via `FromRef<AppState>`.
        let jar = SignedCookieJar::<Key>::from_request_parts(parts, state)
            .await
            .map_err(|_| AuthError::Unauthenticated)?;

        if let Some(token) = cookies::read_session(&jar) {
            return resolve_cookie(auth, &token).await;
        }

        // SignedCookieJar hides cookies whose HMAC fails, which would look
        // identical to sending nothing. A present session cookie that did not
        // verify is a credential the caller meant to use — collapsing that to
        // Unauthenticated lets a tampered cookie fall open to anonymous on
        // resources that allow it.
        if session_cookie_sent(&parts.headers) {
            return Err(AuthError::InvalidCredentials);
        }

        Err(AuthError::Unauthenticated)
    }
}

/// True when the raw `Cookie` header named our session cookie, including
/// values `SignedCookieJar` discards after a failed HMAC.
fn session_cookie_sent(headers: &HeaderMap) -> bool {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|header| {
            header
                .split(';')
                .any(|part| part.trim().split('=').next() == Some(cookies::SESSION_COOKIE_NAME))
        })
}

/// Drop cached bearer entries so a key minted before the ban cannot ride out
/// the 60s TTL, then refuse the request.
async fn reject_if_banned(auth: &AuthState, user: &UserRow) -> Result<(), AuthError> {
    if user.is_actively_banned() {
        auth.cache.invalidate_by_user_id(user.id).await;
        return Err(AuthError::Forbidden);
    }
    Ok(())
}

async fn resolve_bearer(auth: &AuthState, plaintext: &str) -> Result<Principal, AuthError> {
    let hashed = tokens::hash_api_key(plaintext);

    if let Some(cached) = auth.cache.get(&hashed).await
        && cached.expires_at > Utc::now()
    {
        // Re-read: the cached UserRow is a snapshot, so a ban or a revoked
        // `admin_since` set after insert would otherwise keep working until
        // the 60s TTL.
        let Some(user) = auth.users().get(cached.user.id).await? else {
            auth.cache.invalidate_by_key_id(cached.key_id).await;
            return Err(AuthError::InvalidCredentials);
        };
        reject_if_banned(auth, &user).await?;
        return Ok(Principal::ApiKey { user });
    }

    let Some(row) = auth.api_keys().find_by_hash(&hashed).await? else {
        return Err(AuthError::InvalidCredentials);
    };

    if let Some(expires_at) = row.expires_at
        && expires_at <= Utc::now()
    {
        return Err(AuthError::SessionExpired);
    }

    let Some(user) = auth.users().get(row.user_id).await? else {
        return Err(AuthError::InvalidCredentials);
    };
    reject_if_banned(auth, &user).await?;

    let cache_until = row
        .expires_at
        .unwrap_or_else(|| Utc::now() + chrono::Duration::seconds(CACHE_FALLBACK_TTL_SECS));

    auth.cache
        .insert(
            hashed,
            CachedAuth {
                key_id: row.id,
                user: user.clone(),
                expires_at: cache_until,
            },
        )
        .await;

    // Just a usage counter, so a failure here doesn't matter.
    drop(auth.api_keys().touch(row.id).await);

    Ok(Principal::ApiKey { user })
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
        // The cookie resolved a session whose owner is gone — present
        // credentials that do not authenticate, not a missing credential.
        return Err(AuthError::InvalidCredentials);
    };
    reject_if_banned(auth, &user).await?;

    Ok(Principal::Session { user, session })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use axum::http::HeaderMap;
    use axum::http::header::COOKIE;

    use super::session_cookie_sent;
    use crate::services::auth::cookies::SESSION_COOKIE_NAME;

    fn headers_with_cookie(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, value.parse().unwrap());
        headers
    }

    #[test]
    fn session_cookie_sent_detects_the_named_cookie() {
        assert!(session_cookie_sent(&headers_with_cookie(&format!(
            "{SESSION_COOKIE_NAME}=tampered"
        ))));
    }

    #[test]
    fn session_cookie_sent_ignores_unrelated_cookies() {
        assert!(!session_cookie_sent(&headers_with_cookie("other=value")));
        assert!(!session_cookie_sent(&HeaderMap::new()));
    }

    #[test]
    fn session_cookie_sent_finds_the_name_among_several() {
        assert!(session_cookie_sent(&headers_with_cookie(&format!(
            "a=1; {SESSION_COOKIE_NAME}=x; b=2"
        ))));
    }
}
