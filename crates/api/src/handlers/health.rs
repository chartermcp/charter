//! Liveness/readiness probes (`/healthz`, `/readyz`). Intentionally mounted
//! outside the setup gate so probes work pre-install.
//!
//! Filled in by Phase 2 Track A (ported from `api/src/handlers/health.rs`).
//!
//! `/healthz` answers 200 as long as the HTTP server is accepting requests — it
//! touches no dependencies, so a transient database outage never flips it
//! (restarting the process wouldn't fix the database anyway). `/readyz` adds a
//! short database ping and returns 503 when the pool can't answer, which is the
//! signal load balancers / orchestrators want before routing traffic.
//!
//! Both routes are mounted unauthenticated and outside the `/v1/metadata` setup
//! gate, so a probe succeeds before the first user is created.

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

/// Liveness: the process is up and serving. No dependency checks.
async fn healthz() -> (StatusCode, &'static str) {
    (StatusCode::OK, "ok")
}

/// Readiness: the process can reach its database. 200 on a successful ping,
/// 503 otherwise.
async fn readyz(State(state): State<AppState>) -> (StatusCode, &'static str) {
    match state.db().ping().await {
        Ok(()) => (StatusCode::OK, "ready"),
        Err(err) => {
            tracing::warn!(error = %err, "readiness probe failed: database ping");
            (StatusCode::SERVICE_UNAVAILABLE, "not ready")
        }
    }
}
