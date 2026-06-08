use tower_service::Service;
use worker::{ok::Ok, *};

#[derive(Clone)]
struct AppState {}

#[event(fetch)]
async fn fetch(
    req: HttpRequest,
    _env: Env,
    _ctx: Context,
) -> Result<axum::http::Response<axum::body::Body>> {
    let mut router = axum::Router::new()
        .route("/", axum::routing::get(root))
        .route("/foo", axum::routing::get(foo));

    let response = router.call(axum::http::Request::new(req)).await?;

    Ok(response)
}

pub async fn root() -> &'static str {
    "Hello Axum!"
}

pub async fn foo() -> &'static str {
    "Hello, Foo!"
}
