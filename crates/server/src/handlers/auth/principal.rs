//! Works out who is making a request, from an access token / API key in the
//! `Authorization` header or from the session cookie.
//!
//! Opaque credentials and verified PASETO access tokens both resolve to a
//! live `metadata_users` row so `tv` / ban / role stay authoritative.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Key, SignedCookieJar};
use chrono::Utc;
use kernel::access_token::{AccessClaims, AccessTokenError, AuthMethodClaim};
use kernel::db::auth::{SessionRow, UserRow};
use uuid::Uuid;

use crate::http::bearer_token;
use crate::services::auth::AuthState;
use crate::services::auth::access_token;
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
    /// Verified short-lived access token; identity comes from claims.
    AccessToken {
        claims: AccessClaims,
        user: UserRow,
    },
}

impl Principal {
    /// The user behind the credential, whichever kind it is.
    pub(crate) const fn user(&self) -> &UserRow {
        match self {
            Self::Session { user, .. } | Self::ApiKey { user } | Self::AccessToken { user, .. } => {
                user
            }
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
        self.user().name.as_str()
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

        let jar = SignedCookieJar::<Key>::from_request_parts(parts, state)
            .await
            .map_err(|_| AuthError::Unauthenticated)?;

        // Opaque session wins over a possibly-stale access cookie so role/ban
        // changes take effect without waiting for access-token TTL. Clients that
        // want the zero-SQL path send the PASETO as Bearer instead.
        if let Some(token) = cookies::read_session(&jar) {
            return resolve_cookie(auth, &token).await;
        }

        if let Some(access) = cookies::read_access(&jar)
            && access_token::looks_like_access_token(&access)
        {
            return resolve_access_token(auth, &access).await;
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

/// Resolve a Bearer credential the same way `/v1` does (API key or access token).
///
/// Used by Resource MCP (`/v1/mcp`) so tool calls share the data-plane principal
/// model without accepting session cookies.
pub(crate) async fn resolve_bearer_for_mcp(
    auth: &AuthState,
    plaintext: &str,
) -> Result<Principal, AuthError> {
    resolve_bearer(auth, plaintext).await
}

async fn resolve_bearer(auth: &AuthState, plaintext: &str) -> Result<Principal, AuthError> {
    if access_token::looks_like_access_token(plaintext) {
        return resolve_access_token(auth, plaintext).await;
    }

    let hashed = tokens::hash_api_key(plaintext);

    if let Some(cached) = auth.cache.get(&hashed).await
        && cached.expires_at > Utc::now()
    {
        // A disable or revoke from another process has to stick immediately.
        let key = match auth.api_keys().get(cached.key_id).await? {
            Some(key) if key.enabled => key,
            Some(_) | None => {
                auth.cache.invalidate_by_key_id(cached.key_id).await;
                return Err(AuthError::InvalidCredentials);
            }
        };
        if let Some(expires_at) = key.expires_at
            && expires_at <= Utc::now()
        {
            auth.cache.invalidate_by_key_id(cached.key_id).await;
            return Err(AuthError::SessionExpired);
        }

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

async fn resolve_access_token(auth: &AuthState, token: &str) -> Result<Principal, AuthError> {
    let key = access_token::key_from_bytes(auth.token_signing_key().as_slice())
        .map_err(|_| AuthError::InvalidCredentials)?;
    let claims = access_token::verify(&key, token).map_err(|err| match err {
        AccessTokenError::Expired => AuthError::SessionExpired,
        AccessTokenError::Invalid | AccessTokenError::Malformed => AuthError::InvalidCredentials,
    })?;
    // Re-read the user so `tv` / ban / role stay authoritative on the live
    // records path.
    let Some(user) = auth.users().get(claims.user_id).await? else {
        return Err(AuthError::InvalidCredentials);
    };
    if user.token_version != claims.token_version {
        return Err(AuthError::SessionExpired);
    }
    reject_if_banned(auth, &user).await?;
    ensure_access_token_source(auth, &claims).await?;
    Ok(Principal::AccessToken { claims, user })
}

/// API-key tokens need a still-enabled `kid`; session tokens need a live `sid`
/// when one was packed. Without this, revoke/disable would leave `/api` open
/// until the short TTL elapsed while `/v1` already failed closed.
async fn ensure_access_token_source(
    auth: &AuthState,
    claims: &AccessClaims,
) -> Result<(), AuthError> {
    if let Some(kid) = claims.kid {
        let Some(row) = auth.api_keys().get(kid).await? else {
            return Err(AuthError::InvalidCredentials);
        };
        if !row.enabled || row.user_id != claims.user_id {
            return Err(AuthError::InvalidCredentials);
        }
        if let Some(expires_at) = row.expires_at
            && expires_at <= Utc::now()
        {
            return Err(AuthError::SessionExpired);
        }
        return Ok(());
    }

    if let Some(sid) = claims.sid {
        let Some(session) = auth.sessions().get(sid).await? else {
            return Err(AuthError::SessionExpired);
        };
        if session.user_id != claims.user_id || session.expires_at <= Utc::now() {
            return Err(AuthError::SessionExpired);
        }
    }

    Ok(())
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

/// Auth-method telemetry for an access-token principal.
pub(crate) const fn access_token_auth_method(claims: &AccessClaims) -> otel::AuthMethod {
    match claims.amr {
        AuthMethodClaim::Session => otel::AuthMethod::Session,
        AuthMethodClaim::ApiKey => otel::AuthMethod::ApiKey,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use axum::http::HeaderMap;
    use axum::http::header::COOKIE;
    use chrono::Utc;
    use kernel::db::Database;
    use kernel::db::DatabaseError;
    use kernel::db::DatabaseResult;
    use kernel::db::DbFilter;
    use kernel::db::DbListQuery;
    use kernel::db::Record;
    use kernel::db::Transaction;
    use kernel::db::auth::ApiKeyRow;
    use kernel::db::auth::UserRow;
    use serde::Serialize;
    use serde_json::Value;
    use uuid::Uuid;

    use super::Principal;
    use super::resolve_bearer;
    use super::session_cookie_sent;
    use crate::services::auth::AuthConfig;
    use crate::services::auth::AuthState;
    use crate::services::auth::PasswordPolicy;
    use crate::services::auth::cookies::SESSION_COOKIE_NAME;
    use crate::services::auth::error::AuthError;
    use crate::services::auth::oauth::OAuthProviders;
    use crate::services::auth::tokens;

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

    // Hash lookup honors `enabled`, matching `find_by_hash`. Get by id returns
    // the row either way, so a cache hit can see a flipped flag.
    struct ApiKeyDb {
        plaintext: String,
        user_id: Uuid,
        user: Mutex<UserRow>,
        key: Mutex<ApiKeyRow>,
        find_by_hash_calls: AtomicUsize,
        get_by_id_calls: AtomicUsize,
    }

    impl ApiKeyDb {
        fn new() -> Self {
            let now = Utc::now();
            let user_id = Uuid::from_u128(1);
            let key_id = Uuid::from_u128(2);
            let plaintext = "crt_cached_key".to_owned();
            let user = UserRow {
                id: user_id,
                name: "Cached User".to_owned(),
                email: "cached@example.com".to_owned(),
                email_verified: true,
                image: None,
                created_at: now,
                updated_at: now,
                role: Some("user".to_owned()),
                banned: None,
                ban_reason: None,
                ban_expires: None,
                admin_since: None,
                token_version: 0,
            };
            let key = ApiKeyRow {
                id: key_id,
                name: None,
                token_prefix: "crt_ca".to_owned(),
                token_hash: tokens::hash_api_key(&plaintext),
                user_id,
                enabled: true,
                expires_at: None,
                last_request: None,
                request_count: 0,
                created_at: now,
                updated_at: now,
            };
            Self {
                plaintext,
                user_id,
                user: Mutex::new(user),
                key: Mutex::new(key),
                find_by_hash_calls: AtomicUsize::new(0),
                get_by_id_calls: AtomicUsize::new(0),
            }
        }

        fn disable(&self) {
            self.key.lock().expect("key lock").enabled = false;
        }
    }

    fn test_auth_config() -> AuthConfig {
        AuthConfig {
            cookie_signing_key: vec![0; 64],
            token_signing_key: [0; 32],
            session_ttl: Duration::from_secs(60),
            access_token_ttl: Duration::from_secs(900),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".to_owned(),
            base_url: "http://localhost:3000".to_owned(),
            trusted_origins: Vec::new(),
            password_policy: PasswordPolicy::default(),
            providers: OAuthProviders::default(),
            trusted_proxies: Vec::new(),
        }
    }

    fn unused_db() -> DatabaseError {
        DatabaseError::Internal("not used by resolve_bearer".to_owned())
    }

    // `AuthState::new` wants `Arc<dyn Database>`. Cloning through that type
    // does not infer, so coerce from the concrete `Arc` instead.
    fn database_port(store: Arc<ApiKeyDb>) -> Arc<dyn Database> {
        store
    }

    fn json_row(row: &impl Serialize) -> Vec<Value> {
        vec![serde_json::to_value(row).expect("row serializes to json")]
    }

    fn uuid_param(params: &[Value]) -> DatabaseResult<Uuid> {
        let Some(raw) = params.first().and_then(Value::as_str) else {
            return Err(DatabaseError::Internal(
                "expected a uuid parameter".to_owned(),
            ));
        };
        Uuid::parse_str(raw).map_err(|err| DatabaseError::Internal(err.to_string()))
    }

    #[async_trait::async_trait]
    impl Database for ApiKeyDb {
        async fn ping(&self) -> DatabaseResult<()> {
            Err(unused_db())
        }

        async fn insert(&self, _table: &str, _data: &Value) -> DatabaseResult<Record> {
            Err(unused_db())
        }

        async fn get(
            &self,
            _table: &str,
            _id: Uuid,
            _scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            Err(unused_db())
        }

        async fn list(&self, _table: &str, _query: &DbListQuery) -> DatabaseResult<Vec<Record>> {
            Err(unused_db())
        }

        async fn list_by_ids(
            &self,
            _table: &str,
            _ids: &[Uuid],
            _scope: &[DbFilter],
        ) -> DatabaseResult<Vec<Record>> {
            Err(unused_db())
        }

        async fn count(&self, _table: &str, _filter: Option<&DbListQuery>) -> DatabaseResult<i64> {
            Err(unused_db())
        }

        async fn update(
            &self,
            _table: &str,
            _id: Uuid,
            _data: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<Option<Record>> {
            Err(unused_db())
        }

        async fn delete(
            &self,
            _table: &str,
            _id: Uuid,
            _scope: &[DbFilter],
        ) -> DatabaseResult<bool> {
            Err(unused_db())
        }

        async fn scope_admits(
            &self,
            _candidate: &Value,
            _scope: &[DbFilter],
        ) -> DatabaseResult<bool> {
            Err(unused_db())
        }

        async fn execute(&self, sql: &str, params: &[Value]) -> DatabaseResult<Vec<Value>> {
            if sql.contains("token_hash") {
                self.find_by_hash_calls.fetch_add(1, Ordering::Relaxed);
                let key = self.key.lock().expect("key lock").clone();
                let Some(hash) = params.first().and_then(Value::as_str) else {
                    return Err(DatabaseError::Internal(
                        "find_by_hash is missing a hash param".to_owned(),
                    ));
                };
                if key.enabled && key.token_hash == hash {
                    return Ok(json_row(&key));
                }
                return Ok(Vec::new());
            }

            if sql.contains("last_request") {
                return Ok(vec![Value::Null]);
            }

            if sql.contains("metadata_api_keys") {
                self.get_by_id_calls.fetch_add(1, Ordering::Relaxed);
                let key = self.key.lock().expect("key lock").clone();
                if key.id == uuid_param(params)? {
                    return Ok(json_row(&key));
                }
                return Ok(Vec::new());
            }

            if sql.contains("metadata_users") {
                let user = self.user.lock().expect("user lock").clone();
                if user.id == uuid_param(params)? {
                    return Ok(json_row(&user));
                }
                return Ok(Vec::new());
            }

            Err(DatabaseError::Internal(format!(
                "unexpected sql in bearer test double: {sql}"
            )))
        }

        async fn begin(&self) -> DatabaseResult<Box<dyn Transaction>> {
            Err(unused_db())
        }
    }

    #[tokio::test]
    async fn cached_bearer_rejects_a_key_disabled_after_it_was_cached() {
        let store = Arc::new(ApiKeyDb::new());
        let auth = AuthState::new(database_port(Arc::clone(&store)), test_auth_config());
        let hashed = tokens::hash_api_key(&store.plaintext);

        let principal = resolve_bearer(&auth, &store.plaintext)
            .await
            .expect("enabled key authenticates");
        assert_eq!(principal.user_id(), store.user_id);
        assert!(matches!(principal, Principal::ApiKey { .. }));
        assert!(auth.cache.get(&hashed).await.is_some());
        assert_eq!(store.find_by_hash_calls.load(Ordering::Relaxed), 1);
        assert_eq!(store.get_by_id_calls.load(Ordering::Relaxed), 0);

        store.disable();

        let err = resolve_bearer(&auth, &store.plaintext)
            .await
            .expect_err("a disabled cached key must be rejected");
        assert!(matches!(err, AuthError::InvalidCredentials));
        assert_eq!(
            store.find_by_hash_calls.load(Ordering::Relaxed),
            1,
            "the disabled key must be rejected from the cache, not a new hash lookup"
        );
        assert_eq!(
            store.get_by_id_calls.load(Ordering::Relaxed),
            1,
            "the cache hit must load the key by id"
        );
        assert!(
            auth.cache.get(&hashed).await.is_none(),
            "the disabled key's cache entry must be dropped"
        );
    }
}
