//! Authentication service layer (folded in from the former `auth` crate).
//!
//! `AuthService` owns the business logic for the `/api/auth/*` surface:
//! password hashing, token minting, session/api-key/throttle management, and
//! the OAuth code flow. The HTTP handlers in [`crate::handlers::auth`] stay
//! thin — they extract the request (cookies/headers/body), call one of this
//! service's methods, and translate the returned output struct into a
//! `validation::Document` + cookies + status. DB access still goes through the
//! typed `db::auth::*` repositories via the [`AuthState`](state::AuthState)
//! getters.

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
pub(crate) mod state;

pub(crate) mod change_password;

use state::AuthState;

/// Business-logic service for the auth surface. Cheap to clone — it holds a
/// single [`AuthState`] (itself `Arc`/`Pool`-backed).
#[derive(Clone)]
pub(crate) struct AuthService {
    pub(crate) auth: AuthState,
}

impl AuthService {
    pub(crate) const fn new(auth: AuthState) -> Self {
        Self { auth }
    }
}
