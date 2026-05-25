use std::io;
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
    let pool = db::connect_from_env()
        .await
        .map_err(|e| io::Error::other(format!("connect to database: {e}")))?;

    let auth_state = auth::AuthState::new(pool.clone(), auth::AuthConfig::from_env());
    let app_state = api::AppState::new(auth_state);

    Ok(api::router(app_state).call(req).await?)
}
