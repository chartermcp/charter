//! Liveness/readiness probes (`/healthz`, `/readyz`), mounted unauthenticated
//! and outside the setup gate so probes work pre-install.
//!
//! `/healthz` touches no dependencies, so a transient database outage never
//! flips it. `/readyz` pings the database and returns 503 when it can't
//! answer, the signal load balancers need before routing traffic.

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;

use crate::state::AppState;

pub(crate) fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .with_state(state)
}

/// Plaintext probe listener: only [`healthz`], every other path is 404.
pub(crate) fn healthz_only_router() -> Router {
    Router::new().route("/healthz", get(healthz))
}

async fn healthz() -> (StatusCode, &'static str) {
    (StatusCode::OK, "ok")
}

async fn readyz(State(state): State<AppState>) -> (StatusCode, &'static str) {
    match state.db().ping().await {
        Ok(()) => (StatusCode::OK, "ready"),
        Err(err) => {
            tracing::warn!(error = %err, "readiness probe failed: database ping");
            (StatusCode::SERVICE_UNAVAILABLE, "not ready")
        }
    }
}
