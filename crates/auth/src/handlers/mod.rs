//! Handler modules + the nested `Router` builder mounted by `lib::router`.

pub mod change_password;
pub mod session;
pub mod signin;
pub mod signout;
pub mod signup;

use axum::Router;
use axum::routing::{get, post};

use crate::state::AuthState;

pub fn router() -> Router<AuthState> {
    Router::new()
        .route("/sign-up/email", post(signup::handler))
        .route("/sign-in/email", post(signin::handler))
        .route("/sign-out", post(signout::handler))
        .route("/get-session", get(session::handler))
        .route("/change-password", post(change_password::handler))
}
