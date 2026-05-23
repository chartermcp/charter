use axum::{Router, routing::get};
use db::Client;

#[derive(Clone)]
pub struct AppState {
    pub client: Client,
}

/// Base router. Contains routes that don't need any application state — used
/// by both `nido serve` (after `with_auth` is applied) and the Cloudflare
/// Worker target which can't open a Postgres connection.
pub fn router() -> Router {
    Router::new().route("/", get(hello))
}

/// `nido serve` builder. Composes the base router with the auth subrouter
/// mounted at `/api/auth` so existing Snaapi clients can hit the same path
/// they did against the Deno binary.
pub fn router_with_auth(auth_state: auth::AuthState) -> Router {
    router().nest("/api/auth", auth::router(auth_state))
}

async fn hello() -> &'static str {
    "Hello, World!"
}
