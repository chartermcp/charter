use std::sync::Arc;

use tower_service::Service;
use worker::{ok::Ok, *};

#[event(fetch)]
async fn fetch(
    req: HttpRequest,
    env: Env,
    _ctx: Context,
) -> Result<axum::http::Response<axum::body::Body>> {
    // let app_state = api::AppState::new(
    //     db.clone(),
    //     ledger.clone(),
    //     queue.clone(),
    //     auth_state.clone(),
    //     setup.clone(),
    // );
    let router = Router::new().route("/", root).route("/foo", foo);

    let response = router.call(axum::http::Request::new(req)).await?;

    Ok(response)
}

pub async fn root() -> &'static str {
    "Hello Axum!"
}

pub async fn foo() -> &'static str {
    "Hello, Foo!"
}
