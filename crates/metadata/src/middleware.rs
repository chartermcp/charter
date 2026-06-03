//! Request gating for the metadata router.
//!
//! - `require_setup`: short-circuits with a clear 503 when the instance
//!   hasn't completed setup, instead of letting handlers issue queries
//!   that produce generic 500s. Path: if the cached `SetupState` says
//!   ready, pass through. Otherwise re-probe with `setup::Setup` — the
//!   setup wizard may have stamped `installed_at` while the server was up,
//!   in which case we flip the flag and pass through. If the probe reports
//!   not-installed (or fails, e.g. the schema is missing entirely), return
//!   `ApiError::SetupRequired`.
//!
//! - `require_admin`: resolves the request's `auth::Principal` (cookie OR
//!   bearer) and rejects anyone whose `role` doesn't match the configured
//!   admin role. All auth-resolution failures collapse to a single 401
//!   `unauthorized` envelope — the metadata caller doesn't need to
//!   distinguish missing vs invalid vs expired credentials, and the auth
//!   crate already logs the specifics via tracing.

use auth::Principal;
use axum::extract::{FromRequestParts, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ledger::{Actor, Entity};
use setup::Setup;

use crate::AppState;
use crate::error::ApiError;

pub(crate) async fn require_setup(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if state.setup.is_ready() {
        return next.run(req).await;
    }

    match Setup::new(state.pool.clone()).is_installed().await {
        Ok(result) if result.is_installed => {
            state.setup.mark_ready();
            next.run(req).await
        }
        Ok(_) => ApiError::SetupRequired.into_response(),
        Err(err) => {
            tracing::error!(error = %err, "setup probe failed");
            ApiError::SetupRequired.into_response()
        }
    }
}

pub(crate) async fn require_admin(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();

    let Ok(principal) = Principal::from_request_parts(&mut parts, &state.auth).await else {
        return ApiError::Unauthorized.into_response();
    };

    if principal.user().role.as_deref() != Some(state.auth.config.admin_role.as_str()) {
        return ApiError::Forbidden.into_response();
    }

    // Stash the resolved admin as a ledger `Actor` so the registry write
    // handlers — including those in the `fields`/`webhooks` crates, which must
    // not depend on `auth` — can record who made the change without re-running
    // auth resolution.
    let user = principal.user();
    parts.extensions.insert(Actor(Entity {
        kind: "user".to_owned(),
        id: user.id.to_string(),
        label: Some(user.name.clone()),
    }));

    next.run(Request::from_parts(parts, body)).await
}
