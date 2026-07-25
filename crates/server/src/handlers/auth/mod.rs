//! Thin HTTP handlers for the `/api/auth/*` surface, ported from
//! `crates/api/src/handlers/auth/**`.
//!
//! Following the metadata-plane precedent, there is no service layer: each
//! handler extracts the request (cookies/headers/body via [`validation::Valid`]
//! / the [`principal::Principal`] extractor), drives the `db::auth::*`
//! repositories on [`AuthState`](crate::services::auth::AuthState) directly, and
//! renders a `validation::Document` + cookies + status. Errors flow through
//! [`AuthError`](crate::services::auth::error::AuthError).
//!
//! The OAuth social-login routes (`/oauth/{provider}/{authorize,callback}`,
//! US-005) are mounted here too; their thin handlers live in [`oauth`] and the
//! flow logic in [`crate::services::auth::oauth::flow`].

pub(crate) mod api_key;
pub(crate) mod change_password;
pub(crate) mod inputs;
pub(crate) mod oauth;
pub(crate) mod principal;
pub(crate) mod session;
pub(crate) mod sign_in;
pub(crate) mod sign_out;
pub(crate) mod sign_up;
pub(crate) mod token;
pub(crate) mod whoami;

use axum::Router;
use axum::http::HeaderMap;
use axum::routing::{delete, get, post};
use db::auth::UserRow;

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
        // oauth social-login
        .route("/oauth/{provider}/authorize", get(oauth::authorize))
        .route("/oauth/{provider}/callback", get(oauth::callback))
}

/// Convert a configured session TTL (a `u64`-second `std::Duration`) into a
/// `chrono::Duration`, saturating rather than panicking on the (unreachable)
/// overflow — the server denies `expect`/`unwrap`.
pub(crate) fn session_duration(ttl: std::time::Duration) -> chrono::Duration {
    let secs = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
    chrono::Duration::seconds(secs)
}

/// Split a user's comma-separated `role` column into a roles list. Shared by
/// `whoami` and `token` rendering.
pub(crate) fn roles_of(user: &UserRow) -> Vec<&str> {
    user.role
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Best-effort client IP from headers. Trusts `x-forwarded-for` (first hop)
/// when set; falls back to `x-real-ip`; otherwise `"unknown"`. Operators
/// running without a trusted reverse proxy should drop XFF before it reaches
/// this service.
pub(crate) fn client_ip(headers: &HeaderMap) -> String {
    if let Some(value) = headers.get("x-forwarded-for")
        && let Ok(s) = value.to_str()
        && let Some(first) = s.split(',').next()
    {
        let trimmed = first.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Some(value) = headers.get("x-real-ip")
        && let Ok(s) = value.to_str()
    {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    "unknown".to_owned()
}
