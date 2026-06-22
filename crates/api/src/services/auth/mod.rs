//! Authentication service layer (folded in from the former `auth` crate).
//!
//! `AuthService` owns the business logic for the `/api/auth/*` surface:
//! password hashing, token minting, session/api-key/throttle management, and
//! the OAuth code flow. The HTTP handlers in [`crate::handlers::auth`] stay
//! thin — they extract the request (cookies/headers/body), call one of this
//! service's methods, and translate the returned output struct into a
//! `validation::Document` + cookies + status. DB access goes through the typed
//! `db::auth::*` repositories via this service's getters.
//!
//! The service is also the single auth dependency bundle held on
//! [`AppState`](crate::AppState) (resolved via `state.auth()`): the `Principal`
//! extractor and the OAuth helpers borrow it as `&AuthService`, and
//! `SignedCookieJar` pulls its signing key from `state.auth().cookie_key` via
//! `FromRef<AppState>`.

pub(crate) mod api_key;
pub(crate) mod cache;
pub(crate) mod config;
pub(crate) mod cookies;
pub(crate) mod oauth;
pub(crate) mod password;
pub(crate) mod sign_in;
pub(crate) mod sign_up;
pub(crate) mod token;
pub mod tokens;

pub(crate) mod session;

pub(crate) mod change_password;

use std::time::Duration;

use axum_extra::extract::cookie::Key;
use db::Pool;
use db::auth::{Accounts, ApiKeys, Sessions, TokenThrottles, Users};

use cache::AuthCache;
use config::AuthConfig;

/// Business-logic service plus the auth dependency bundle for the
/// `/api/auth/*` surface. Cheap to clone — every field is either a `Pool`
/// clone (`Arc`-backed), a key that owns a small buffer, an `Arc` around the
/// moka cache, or an `Arc`-backed `reqwest::Client`.
#[derive(Clone)]
pub(crate) struct AuthService {
    pub(crate) pool: Pool,
    pub(crate) config: AuthConfig,
    pub(crate) cookie_key: Key,
    pub(crate) cache: AuthCache,
    /// HTTP client used to call the OAuth providers' token + userinfo
    /// endpoints. Single client for connection-pool reuse.
    pub(crate) http: reqwest::Client,
}

impl AuthService {
    pub(crate) fn new(pool: Pool, config: AuthConfig) -> Self {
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
