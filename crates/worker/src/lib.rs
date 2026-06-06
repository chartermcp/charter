use tower_service::Service;
use worker::{ok::Ok, *};

#[derive(Clone)]
struct AppState {}

#[event(fetch)]
async fn fetch(
    req: HttpRequest,
    env: Env,
    _ctx: Context,
) -> Result<axum::http::Response<axum::body::Body>> {
    return Ok(axum::http::Response::new(axum::body::Body::from("dddd")));
}

pub async fn root() -> &'static str {
    "Hello Axum!"
}

pub async fn foo() -> &'static str {
    "Hello, Foo!"
}
