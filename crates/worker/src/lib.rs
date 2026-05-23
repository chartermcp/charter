use tower_service::Service;
use worker::{Context, Env, HttpRequest, Result, event, wasm_bindgen};

#[event(start)]
fn start() {
    console_error_panic_hook::set_once();
}

#[event(fetch)]
async fn fetch(
    req: HttpRequest,
    _env: Env,
    _ctx: Context,
) -> Result<axum::http::Response<axum::body::Body>> {
    Ok(api::router().call(req).await?)
}
