use axum::{Router, routing::get};

pub fn router() -> Router {
    Router::new().route("/", get(hello))
}

async fn hello() -> &'static str {
    "Hello, World!"
}
