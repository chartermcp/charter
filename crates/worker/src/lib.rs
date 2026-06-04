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

    // Cloudflare Workers can't open the OTLP gRPC endpoint, so we hand the
    // app a no-export OTel handle. Counters and histograms still operate
    // in-memory; nothing is shipped anywhere.
    let otel = otel::Otel::builder()
        .service_name("snaapi-worker")
        .service_version(env!("CARGO_PKG_VERSION"))
        .disable_metrics()
        .disable_logs()
        .build()
        .map_err(|e| io::Error::other(format!("init otel: {e}")))?;

    // Seed the setup gate as not-ready so the first request re-probes the
    // database; a Workers instance is short-lived, so the in-process flag is
    // effectively per-cold-start anyway.
    let app_state = api::AppState::new(auth_state, otel, api::SetupState::new(false));

    Ok(api::router(app_state).call(req).await?)
}
