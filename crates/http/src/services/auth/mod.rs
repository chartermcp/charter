//! Identity context — application half (password, OAuth, cookies, tokens).
//!
//! Persistence is `database::db::auth`. Map resolved credentials to
//! [`database::v1::Actor`] at the server edge (middleware); keep `Principal` out
//! of `kernel`. [`AuthState`] is the dependency bundle for middleware, the
//! `Principal` extractor, and `/api/auth/*` handlers; hangs off
//! [`AppState`](crate::AppState) via `state.auth()`.

pub(crate) mod access_token;
pub(crate) mod cache;
pub(crate) mod config;
pub(crate) mod cookies;
pub(crate) mod credentials;
pub(crate) mod error;
pub(crate) mod oauth;
pub mod password;
pub(crate) mod sign_in;
pub(crate) mod throttle;
pub mod tokens;

use std::sync::Arc;
use std::time::Duration;

use axum_extra::extract::cookie::Key;
use database::db::Database;
use database::db::auth::{Accounts, ApiKeys, Sessions, TokenThrottles, Users};

pub(crate) use self::config::AuthConfig;
pub use credentials::PasswordPolicy;

use cache::AuthCache;

/// The auth dependency bundle borrowed by the middleware, the `Principal`
/// extractor, and the `/api/auth/*` handlers. Cheap to clone (all fields
/// `Arc`-backed or small).
#[derive(Clone)]
pub(crate) struct AuthState {
    db: Arc<dyn Database>,
    config: AuthConfig,
    cookie_key: Key,
    pub(crate) cache: AuthCache,
    /// Reused across the OAuth flow's token + userinfo calls for connection pooling.
    pub(crate) http: reqwest::Client,
}

impl AuthState {
    pub(crate) fn new(db: Arc<dyn Database>, config: AuthConfig) -> Self {
        let cookie_key = config.cookie_key();
        // `build()` only fails on TLS backend init (impossible with rustls
        // compiled in); fall back rather than `expect`/`unwrap`.
        Self {
            db,
            config,
            cookie_key,
            cache: AuthCache::new(),
            http: build_http_client(),
        }
    }

    /// 32-byte material for PASETO v4.local access tokens.
    pub(crate) const fn token_signing_key(&self) -> &[u8; 32] {
        &self.config.token_signing_key
    }

    /// Replace the `Database` port handle. Used by `AppState::with_telemetry`,
    /// which rebuilds the shared `db` port after construction and must
    /// propagate the new handle so auth queries keep emitting telemetry.
    pub(crate) fn set_db(&mut self, db: Arc<dyn Database>) {
        self.db = db;
    }

    pub(crate) const fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// Signing key for `SignedCookieJar`.
    pub(crate) fn cookie_key(&self) -> Key {
        self.cookie_key.clone()
    }

    pub(crate) fn users(&self) -> Users {
        Users::new(Arc::clone(&self.db))
    }

    pub(crate) fn sessions(&self) -> Sessions {
        Sessions::new(Arc::clone(&self.db))
    }

    pub(crate) fn accounts(&self) -> Accounts {
        Accounts::new(Arc::clone(&self.db))
    }

    pub(crate) fn api_keys(&self) -> ApiKeys {
        ApiKeys::new(Arc::clone(&self.db))
    }

    pub(crate) fn token_throttles(&self) -> TokenThrottles {
        TokenThrottles::new(Arc::clone(&self.db))
    }
}

fn build_http_client() -> reqwest::Client {
    let builder = || {
        crate::outbound::with_mozilla_roots(
            reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .connect_timeout(Duration::from_secs(3)),
        )
    };
    builder().build().unwrap_or_else(|err| {
        tracing::warn!(%err, "failed to build auth http client, retrying");
        // rustls is compiled in; a second failure is a programmer bug at startup.
        #[expect(clippy::expect_used)]
        builder().build().expect("auth http client with timeouts")
    })
}
