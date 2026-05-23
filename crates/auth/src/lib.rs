//! HTTP layer for password auth, sessions, API keys, and (later) OIDC.
//!
//! Mount the router at `/api/auth` from the API crate:
//! ```ignore
//! let auth = auth::router(auth::AuthState::new(pool, auth::AuthConfig::from_env()));
//! Router::new().nest("/api/auth", auth)
//! ```

pub mod cache;
pub mod config;
pub mod cookies;
pub mod error;
pub mod extract;
mod handlers;
pub mod middleware;
pub mod password;
pub mod state;
pub mod tokens;

pub use config::AuthConfig;
pub use error::{AuthError, AuthResult};
pub use extract::JsonBody;
pub use middleware::Principal;
pub use state::AuthState;

use axum::Router;

/// Build the auth subrouter. Routes are registered relative to the mount
/// point; nest it under `/api/auth` from the parent.
pub fn router(state: AuthState) -> Router {
    handlers::router().with_state(state)
}
