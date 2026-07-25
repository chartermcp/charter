//! Authentication service bundle, ported (and trimmed) from the `api` crate.
//!
//! [`AuthState`] is the dependency bundle the auth middleware, the `Principal`
//! extractor, and the `/api/auth/*` handlers borrow: it owns the `db::Pool`
//! (for the typed `db::auth::*` repositories), the loaded [`AuthConfig`], the
//! cookie signing [`Key`], and the in-process verification [`AuthCache`]. It
//! hangs off [`AppState`](crate::AppState) via `state.auth()`.
//!
//! Per the metadata-plane precedent, there is no separate `AuthService`: the
//! thin handlers in [`crate::handlers::auth`] drive these repositories (plus
//! the [`password`]/[`tokens`]/[`cookies`] helpers) directly.

pub(crate) mod cache;
pub(crate) mod config;
pub(crate) mod cookies;
pub(crate) mod error;
pub(crate) mod oauth;
pub(crate) mod password;
pub mod tokens;

use std::time::Duration;

use axum_extra::extract::cookie::Key;
use db::Pool;
use db::auth::{Accounts, ApiKeys, Sessions, TokenThrottles, Users};

pub(crate) use config::AuthConfig;

use cache::AuthCache;

/// The auth dependency bundle borrowed by the middleware, the `Principal`
/// extractor, and the `/api/auth/*` handlers. Cheap to clone: a `Pool` clone
/// (`Arc`-backed), the small `AuthConfig`, a `Key` (small owned buffer), an
/// `Arc`-backed moka cache, and an `Arc`-backed `reqwest::Client`.
#[derive(Clone)]
pub(crate) struct AuthState {
    pool: Pool,
    config: AuthConfig,
    cookie_key: Key,
    pub(crate) cache: AuthCache,
    /// HTTP client used by the OAuth flow to call the providers' token +
    /// userinfo endpoints. A single client is reused for connection pooling.
    pub(crate) http: reqwest::Client,
}

impl AuthState {
    pub(crate) fn new(pool: Pool, config: AuthConfig) -> Self {
        let cookie_key = config.cookie_key();
        // `build()` only fails on TLS backend init, which is impossible with
        // rustls compiled in; fall back to the default client rather than
        // `expect`/`unwrap` (denied crate-wide).
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            pool,
            config,
            cookie_key,
            cache: AuthCache::new(),
            http,
        }
    }

    /// The loaded auth configuration (cookie flags, session TTL, password
    /// policy, email-login toggles).
    pub(crate) const fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// Signing key for `SignedCookieJar`.
    pub(crate) fn cookie_key(&self) -> Key {
        self.cookie_key.clone()
    }

    pub(crate) fn users(&self) -> Users {
        Users::new(self.pool.clone())
    }

    pub(crate) fn sessions(&self) -> Sessions {
        Sessions::new(self.pool.clone())
    }

    pub(crate) fn accounts(&self) -> Accounts {
        Accounts::new(self.pool.clone())
    }

    pub(crate) fn api_keys(&self) -> ApiKeys {
        ApiKeys::new(self.pool.clone())
    }

    pub(crate) fn token_throttles(&self) -> TokenThrottles {
        TokenThrottles::new(self.pool.clone())
    }
}
