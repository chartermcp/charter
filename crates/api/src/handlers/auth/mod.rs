//! Thin HTTP handlers for the `/api/auth/*` surface. Each handler extracts the
//! request (cookies/headers/body/principal), calls an [`AuthService`] method,
//! and translates the returned output struct into cookies + a
//! `validation::Document` + status. The business logic lives in
//! [`crate::services::auth`].
//!
//! These routes are documented by hand in `crates/openapi/src/auth.rs` (which
//! feeds `/openapi.json` and the `/docs` site); keep the two in sync when
//! adding or changing a route.
//!
//! [`AuthService`]: crate::services::auth::AuthService

pub(crate) mod api_key;
pub(crate) mod change_password;
pub(crate) mod oauth;
pub(crate) mod session;
pub(crate) mod sign_in;
pub(crate) mod sign_out;
pub(crate) mod sign_up;
pub(crate) mod token;
pub(crate) mod whoami;

use axum::Router;
use axum::routing::{delete, get, post};

use crate::state::AppState;

/// Build the auth subrouter. Routes are registered relative to the mount point;
/// the caller nests it under `/api/auth` and finalizes with `.with_state(...)`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        // password core
        .route("/sign-up/email", post(sign_up::handler))
        .route("/sign-in/email", post(sign_in::handler))
        .route("/sign-out", post(sign_out::handler))
        .route("/get-session", get(session::handler))
        .route("/change-password", post(change_password::handler))
        // bearer / api-key
        .route("/api-key", post(api_key::create).get(api_key::list))
        .route("/api-key/{id}", delete(api_key::revoke))
        .route("/whoami", get(whoami::handler))
        .route("/token", post(token::handler))
        // oauth social login
        .route("/oauth/{provider}/authorize", get(oauth::authorize))
        .route("/oauth/{provider}/callback", get(oauth::callback))
}
