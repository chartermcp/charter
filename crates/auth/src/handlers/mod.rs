//! Handler modules + the nested `Router` builder mounted by `lib::router`.
//!
//! These routes are documented by hand in `crates/openapi/src/auth.rs`
//! (which feeds `/openapi.json` and the `/docs` site); keep the two in sync
//! when adding or changing a route.

pub(crate) mod api_key;
pub(crate) mod change_password;
pub(crate) mod session;
pub(crate) mod signin;
pub(crate) mod signout;
pub(crate) mod signup;
pub(crate) mod token;
pub(crate) mod whoami;

use axum::Router;
use axum::routing::{delete, get, post};

use crate::state::AuthState;

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        // password core
        .route("/sign-up/email", post(signup::handler))
        .route("/sign-in/email", post(signin::handler))
        .route("/sign-out", post(signout::handler))
        .route("/get-session", get(session::handler))
        .route("/change-password", post(change_password::handler))
        // bearer / api-key
        .route("/api-key", post(api_key::create).get(api_key::list))
        .route("/api-key/{id}", delete(api_key::revoke))
        .route("/whoami", get(whoami::handler))
        .route("/token", post(token::handler))
}
