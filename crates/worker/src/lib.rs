use axum::{Router, routing::get};
use tower_service::Service;
use worker::{ok::Ok, *};

fn router() -> Router {
    Router::new().route("/", get(root))
}

#[event(fetch)]
async fn fetch(
    req: HttpRequest,
    _env: Env,
    _ctx: Context,
) -> Result<axum::http::Response<axum::body::Body>> {
    let response = router().call(req).await?;

    Ok(response)
}

pub async fn root() -> &'static str {
    "Hello Axum!"
}

pub async fn foo() -> &'static str {
    "Hello, Foo!"
}
