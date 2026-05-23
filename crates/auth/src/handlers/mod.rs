//! Handler modules + the nested `Router` builder mounted by `lib::router`.

pub mod api_key;
pub mod change_password;
pub mod session;
pub mod signin;
pub mod signout;
pub mod signup;
pub mod token;
pub mod whoami;

use axum::Router;
use axum::routing::{delete, get, post};

use crate::state::AuthState;

pub fn router() -> Router<AuthState> {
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
