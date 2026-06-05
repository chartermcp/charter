use axum::{Router, routing::get};
use tower_service::Service;
use worker::*;

/// AppState's readonly fields are all `Arc<T>` for safe sharing between threads
#[derive(Clone)]
struct AppState {
    _something: String,
}

fn router(_env: Env) -> Router {
    let app_state = AppState {
        _something: "Hello, World!".to_string(),
    };

    Router::new()
        .route("/", get(root))
        .route("/foo", get(foo))
        .with_state(app_state)
}

#[event(fetch)]
async fn fetch(
    req: HttpRequest,
    env: Env,
    _ctx: Context,
) -> Result<axum::http::Response<axum::body::Body>> {
    Ok(router(env).call(req).await?)
}

pub async fn root() -> &'static str {
    "Hello Axum!"
}

pub async fn foo() -> &'static str {
    "Hello, Foo!"
}
