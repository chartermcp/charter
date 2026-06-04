//! `require_setup`: the shared gate that keeps a router closed until the
//! instance is installed.
//!
//! Generic over the router state `S`: any state that can hand out a
//! [`SetupState`] and a [`Pool`] via [`FromRef`] can mount it. That lets the
//! same middleware guard both the `metadata` registry router and the `api` data
//! plane / auth surface without either crate depending on the other.
//!
//! Path: if the cached `SetupState` says ready, pass through. Otherwise
//! re-probe the database — the install handler may have stamped the `setup`
//! table while the server was up — and flip the flag on success. A probe that
//! reports not-installed (or fails) yields a 503 `setup_required`.

use axum::extract::{FromRef, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use db::Pool;
use validation::ErrorDocument;

use crate::{Setup, SetupState};

pub async fn require_setup<S>(State(state): State<S>, req: Request, next: Next) -> Response
where
    S: Send + Sync + 'static,
    SetupState: FromRef<S>,
    Pool: FromRef<S>,
{
    let ready = SetupState::from_ref(&state);
    if ready.is_ready() {
        return next.run(req).await;
    }

    let pool = Pool::from_ref(&state);
    match Setup::new(pool).is_installed().await {
        Ok(result) if result.is_installed => {
            ready.mark_ready();
            next.run(req).await
        }
        Ok(_) => setup_required(),
        Err(err) => {
            tracing::error!(error = %err, "setup probe failed");
            setup_required()
        }
    }
}

fn setup_required() -> Response {
    ErrorDocument::single(
        StatusCode::SERVICE_UNAVAILABLE,
        "setup_required",
        "Service Unavailable",
        "the instance has not completed setup; POST /v1/metadata/setup to install",
    )
    .into_response_with(StatusCode::SERVICE_UNAVAILABLE)
}
