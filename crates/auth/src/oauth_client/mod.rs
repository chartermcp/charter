//! Social-login OAuth client (Phase 6a). We are the **OAuth 2.0 client** here,
//! not the provider — the OIDC provider side is `oauth_provider` (Phase 6b).
//!
//! Two routes per provider:
//! - `GET /api/auth/oauth/{provider}/authorize` → 302 to the provider's
//!   authorization endpoint with `state` (CSRF) and `code_challenge` (PKCE).
//! - `GET /api/auth/oauth/{provider}/callback`  → completes the code flow,
//!   creates / links the local user, sets a session cookie.
//!
//! Sub-modules are flat by responsibility:
//! - `provider` — `Provider` enum + `ProviderConfig` + env loading.
//! - `pkce`     — RFC 7636 S256 verifier/challenge.
//! - `state`    — short-lived signed state cookie.
//! - `profile`  — provider-specific userinfo → normalized `OAuthProfile`.
//! - `authorize`/`callback` — the two handlers.

mod authorize;
mod callback;
mod pkce;
mod profile;
pub mod provider;
mod state;

use axum::Router;
use axum::routing::get;

use crate::state::AuthState;

pub use provider::{OAuthProviders, Provider, ProviderConfig};

pub fn router() -> Router<AuthState> {
    Router::new()
        .route("/oauth/{provider}/authorize", get(authorize::handler))
        .route("/oauth/{provider}/callback", get(callback::handler))
}
