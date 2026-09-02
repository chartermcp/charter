//! Works out who is making a request, from an API key in the `Authorization`
//! header or from the session cookie.
//!
//! Data plane only. The control plane has its own extractor sharing no code with
//! this one, so neither plane's credentials work on the other.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Key, SignedCookieJar};
use chrono::Utc;
use db::auth::{ApiKeyOwner, ServiceAccountRow, SessionRow, UserRow};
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

/// Whom an API key belongs to. Always exactly one of the two, enforced by the
/// `metadata_api_keys_exactly_one_owner` constraint.
#[derive(Debug, Clone)]
pub(crate) enum KeyOwner {
    User(UserRow),
    ServiceAccount(ServiceAccountRow),
}

/// Whoever made the request.
#[derive(Debug, Clone)]
pub(crate) enum Principal {
    Session {
        user: UserRow,
        #[expect(dead_code)] // Carried for handlers that revoke the current session.
        session: SessionRow,
    },
    ApiKey {
        owner: KeyOwner,
    },
}

impl Principal {
    /// The role matched against `metadata_permissions.role`. `None` means no role at
    /// all, which gets no permissions rather than a default set.
    pub(crate) fn role(&self) -> Option<&str> {
        match self {
            Self::Session { user, .. }
            | Self::ApiKey {
                owner: KeyOwner::User(user),
                ..
            } => user.role.as_deref(),
            Self::ApiKey {
                owner: KeyOwner::ServiceAccount(account),
                ..
            } => Some(&account.role),
        }
    }

    /// The acting user's id, or `None` for a service account. Permission
    /// filters on `claim: "id"` read this, so a service account matches no rows
    /// rather than standing in for someone.
    pub(crate) const fn user_id(&self) -> Option<Uuid> {
        match self {
            Self::Session { user, .. }
            | Self::ApiKey {
                owner: KeyOwner::User(user),
                ..
            } => Some(user.id),
            Self::ApiKey {
                owner: KeyOwner::ServiceAccount(_),
                ..
            } => None,
        }
    }

    /// The acting service account's id, or `None` for a human.
    pub(crate) const fn service_account_id(&self) -> Option<Uuid> {
        match self {
            Self::Session { .. }
            | Self::ApiKey {
                owner: KeyOwner::User(_),
                ..
            } => None,
            Self::ApiKey {
                owner: KeyOwner::ServiceAccount(account),
                ..
            } => Some(account.id),
        }
    }

    /// `(kind, id)` for audit records. Not a `ledger` type, so auth doesn't
    /// depend on the audit crate.
    pub(crate) const fn identity(&self) -> (&'static str, Uuid) {
        match self {
            Self::Session { user, .. }
            | Self::ApiKey {
                owner: KeyOwner::User(user),
                ..
            } => ("user", user.id),
            Self::ApiKey {
                owner: KeyOwner::ServiceAccount(account),
                ..
            } => ("service_account", account.id),
        }
    }

    /// Display label for audit records.
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Session { user, .. }
            | Self::ApiKey {
                owner: KeyOwner::User(user),
                ..
            } => &user.name,
            Self::ApiKey {
                owner: KeyOwner::ServiceAccount(account),
                ..
            } => &account.name,
        }
    }
}

impl registry::authz::Claims for Principal {
    /// `id` is the acting user (`None` for a service account); `service_account_id`
    /// is the acting machine identity; anything else is unknown and fails closed.
    fn resolve(&self, claim: &str) -> Option<serde_json::Value> {
        match claim {
            "id" => self
                .user_id()
                .map(|id| serde_json::Value::String(id.to_string()))
                .or_else(|| {
                    tracing::debug!(
                        "permission claims `id` but the caller is not a user — failing closed",
                    );
                    None
                }),
            "service_account_id" => self
                .service_account_id()
                .map(|id| serde_json::Value::String(id.to_string())),
            other => {
                tracing::warn!(claim = other, "unknown permission claim — failing closed");
                None
            }
        }
    }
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
        if let KeyOwner::User(user) = &cached.owner {
            // Re-read: the cached UserRow is a snapshot, so a ban set after
            // insert would otherwise keep working until the 60s TTL.
            let Some(user) = auth.users().get(user.id).await? else {
                auth.cache.invalidate_by_key_id(cached.key_id).await;
                return Err(AuthError::InvalidCredentials);
            };
            reject_if_banned(auth, &user).await?;
            return Ok(Principal::ApiKey {
                owner: KeyOwner::User(user),
            });
        }
        return Ok(Principal::ApiKey {
            owner: cached.owner,
        });
    }

    let Some(row) = auth.api_keys().find_by_hash(&hashed).await? else {
        return Err(AuthError::InvalidCredentials);
    };

    if let Some(expires_at) = row.expires_at
        && expires_at <= Utc::now()
    {
        return Err(AuthError::SessionExpired);
    }

    // A key with no owner is corrupt; don't guess who was meant.
    let Some(owner_ref) = row.owner() else {
        tracing::error!(
            key_id = %row.id,
            "api_keys row has no single owner; refusing to authenticate",
        );
        return Err(AuthError::InvalidCredentials);
    };

    let owner = match owner_ref {
        ApiKeyOwner::User(user_id) => {
            let Some(user) = auth.users().get(user_id).await? else {
                return Err(AuthError::InvalidCredentials);
            };
            reject_if_banned(auth, &user).await?;
            KeyOwner::User(user)
        }
        ApiKeyOwner::ServiceAccount(account_id) => {
            let Some(account) = auth.service_accounts().get(account_id).await? else {
                return Err(AuthError::InvalidCredentials);
            };
            // Checked here rather than stored on the key, so disabling an
            // account doesn't mean revoking all its keys one by one.
            if account.disabled {
                return Err(AuthError::InvalidCredentials);
            }
            KeyOwner::ServiceAccount(account)
        }
    };

    let cache_until = row
        .expires_at
        .unwrap_or_else(|| Utc::now() + chrono::Duration::seconds(CACHE_FALLBACK_TTL_SECS));

    auth.cache
        .insert(
            hashed,
            CachedAuth {
                key_id: row.id,
                owner: owner.clone(),
                expires_at: cache_until,
            },
        )
        .await;

    // Just a usage counter, so a failure here doesn't matter.
    drop(auth.api_keys().touch(row.id).await);

    Ok(Principal::ApiKey { owner })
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
