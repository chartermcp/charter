//! HTTP layer for password auth, sessions, API keys, OAuth social login, and
//! (later) the OIDC provider.
//!
//! Mount the router at `/api/auth` from the API crate:
//! ```ignore
//! let auth = auth::router(auth::AuthState::new(pool, auth::AuthConfig::from_env()));
//! Router::new().nest("/api/auth", auth)
//! ```

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

pub mod cache;
pub mod config;
pub mod cookies;
pub mod error;
pub mod extract;
mod handlers;
mod headers;
pub mod middleware;
pub mod oauth_client;
pub mod password;
pub mod state;
pub mod tokens;

pub use config::AuthConfig;
pub use error::{AuthError, AuthResult};
pub use extract::JsonBody;
pub use middleware::Principal;
pub use oauth_client::{OAuthProviders, Provider, ProviderConfig};
pub use state::AuthState;

use axum::Router;

/// Build the auth subrouter. Routes are registered relative to the mount
/// point; nest it under `/api/auth` from the parent.
pub fn router(state: AuthState) -> Router {
    handlers::router()
        .merge(oauth_client::router())
        .with_state(state)
}
