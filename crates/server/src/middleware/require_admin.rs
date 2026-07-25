//! `require_admin` gate for the `/v1/metadata` registry + ledger subtree.
//!
//! Resolves the request's [`Principal`](crate::handlers::auth::principal::Principal)
//! (cookie OR bearer) and rejects anyone whose `role` doesn't match the
//! configured admin role. All auth-resolution failures collapse to a single
//! `401 unauthorized` JSON:API envelope — the caller doesn't need to distinguish
//! missing vs invalid vs expired credentials.
//!
//! On success it stashes the resolved admin as a [`ledger::Actor`] on the
//! request extensions so the registry write handlers (including the merged
//! `ledger` crate, which must not depend on `auth`) can record who made the
//! change without re-running auth resolution.
//!
//! Ported from `crates/api/src/middleware/require_admin.rs`. The wire contract
//! is `api`'s (lowercase JSON:API `unauthorized`/`forbidden` codes), matching
//! `tests/tests/metadata_auth.rs`.

use axum::extract::{FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use ledger::{Actor, Entity};
use validation::ErrorDocument;

use crate::handlers::auth::principal::Principal;
use crate::state::AppState;

pub(crate) async fn require_admin(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = req.into_parts();

    let Ok(principal) = Principal::from_request_parts(&mut parts, &state).await else {
        return unauthorized();
    };

    if principal.user().role.as_deref() != Some(state.auth().config().admin_role.as_str()) {
        return forbidden();
    }

    let user = principal.user();
    parts.extensions.insert(Actor(Entity {
        kind: "user".to_owned(),
        id: user.id.to_string(),
        label: Some(user.name.clone()),
    }));

    next.run(Request::from_parts(parts, body)).await
}

/// `401 unauthorized` — no usable admin credential resolved.
fn unauthorized() -> Response {
    ErrorDocument::single(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Unauthorized",
        "authentication required",
    )
    .into_response_with(StatusCode::UNAUTHORIZED)
}

/// `403 forbidden` — authenticated, but not the admin role.
fn forbidden() -> Response {
    ErrorDocument::single(
        StatusCode::FORBIDDEN,
        "forbidden",
        "Forbidden",
        "admin role required",
    )
    .into_response_with(StatusCode::FORBIDDEN)
}
