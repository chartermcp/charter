//! Shared state passed to every auth handler. Cheap to clone (everything
//! inside is either a `Pool` clone (`Arc`-backed), a key that owns a small
//! buffer, or an `Arc` around the moka cache).

use std::time::Duration;

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use db::Pool;
use db::auth::{Accounts, ApiKeys, Sessions, TokenThrottles, Users, Verifications};

use crate::cache::AuthCache;
use crate::config::AuthConfig;

#[derive(Clone)]
pub struct AuthState {
    pub pool: Pool,
    pub config: AuthConfig,
    pub cookie_key: Key,
    pub cache: AuthCache,
    /// HTTP client used to call the OAuth providers' token + userinfo
    /// endpoints. Single client for connection-pool reuse.
    pub http: reqwest::Client,
}

impl AuthState {
    pub fn new(pool: Pool, config: AuthConfig) -> Self {
        let cookie_key = Key::from(&config.cookie_signing_key);
        #[allow(clippy::expect_used)]
        // infallible: reqwest::ClientBuilder::build() only fails on TLS init, which is impossible with rustls compiled in
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("reqwest client always builds with default rustls features");
        Self {
            pool,
            config,
            cookie_key,
            cache: AuthCache::new(),
            http,
        }
    }

    /// Test-only constructor that lets the harness inject a pre-built
    /// `reqwest::Client` (for stubbed wiremock providers, custom timeouts,
    /// or future SSRF guards).
    pub fn with_http_client(pool: Pool, config: AuthConfig, http: reqwest::Client) -> Self {
        let cookie_key = Key::from(&config.cookie_signing_key);
        Self {
            pool,
            config,
            cookie_key,
            cache: AuthCache::new(),
            http,
        }
    }

    pub fn users(&self) -> Users {
        Users::new(self.pool.clone())
    }

    pub fn sessions(&self) -> Sessions {
        Sessions::new(self.pool.clone())
    }

    pub fn accounts(&self) -> Accounts {
        Accounts::new(self.pool.clone())
    }

    pub fn verifications(&self) -> Verifications {
        Verifications::new(self.pool.clone())
    }

    pub fn api_keys(&self) -> ApiKeys {
        ApiKeys::new(self.pool.clone())
    }

    pub fn token_throttles(&self) -> TokenThrottles {
        TokenThrottles::new(self.pool.clone())
    }
}

// SignedCookieJar pulls its `Key` out of the application state via `FromRef`.
impl FromRef<AuthState> for Key {
    fn from_ref(state: &AuthState) -> Self {
        state.cookie_key.clone()
    }
}
