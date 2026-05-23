use axum::{Router, routing::get};
use db::Pool;

#[derive(Clone)]
pub struct AppState {
    pub pool: Pool,
}

pub fn router() -> Router {
    Router::new().route("/", get(hello))
}

async fn hello() -> &'static str {
    "Hello, World!"
}
