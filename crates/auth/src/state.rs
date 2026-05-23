//! Shared state passed to every auth handler. Cheap to clone (everything
//! inside is either a `Pool` clone (`Arc`-backed) or a key that owns a small
//! buffer).

use axum::extract::FromRef;
use axum_extra::extract::cookie::Key;
use db::Pool;
use db::auth::{Accounts, Sessions, Users, Verifications};

use crate::config::AuthConfig;

#[derive(Clone)]
pub struct AuthState {
    pub pool: Pool,
    pub config: AuthConfig,
    pub cookie_key: Key,
}

impl AuthState {
    pub fn new(pool: Pool, config: AuthConfig) -> Self {
        let cookie_key = Key::from(&config.cookie_signing_key);
        Self { pool, config, cookie_key }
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
}

// SignedCookieJar pulls its `Key` out of the application state via `FromRef`.
impl FromRef<AuthState> for Key {
    fn from_ref(state: &AuthState) -> Self {
        state.cookie_key.clone()
    }
}
