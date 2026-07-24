//! The `/v1/metadata` registry plane: CRUD over the `resources`, `fields`,
//! `permissions`, and `webhooks` tables. Toggled by the `--no-metadata` flag
//! plus [`disabled_from_env`].
//!
//! Ported out of the `api` crate. The service layer went away in the move —
//! each handler drives its `db` repository directly — but the request
//! validation ([`validation::Valid`] over the DTOs in [`inputs`]) and the
//! JSON:API response shaping ([`jsonapi`]) came across unchanged, so the wire
//! contract is the same.
//!
//! **This router is deliberately ungated.** It carries no authentication or
//! admin check; the parent that merges it owns those guards, exactly as
//! `ledger::routes` expects. `api::router` layers `require_setup` +
//! `require_admin` over it today.

pub(crate) mod error;
pub(crate) mod fields;
pub(crate) mod inputs;
pub(crate) mod jsonapi;
pub(crate) mod permissions;
pub(crate) mod resources;
pub(crate) mod webhooks;

use axum::Router;
use axum::routing::get;

use crate::state::AppState;

/// Build the registry router. Owns its full paths so the composition root can
/// `.merge` it alongside the API router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/v1/metadata/resources",
            get(resources::list).post(resources::create),
        )
        .route(
            "/v1/metadata/resources/{id}",
            get(resources::get)
                .patch(resources::update)
                .delete(resources::delete),
        )
        .route(
            "/v1/metadata/permissions",
            get(permissions::list).post(permissions::create),
        )
        .route(
            "/v1/metadata/permissions/{id}",
            get(permissions::get)
                .patch(permissions::update)
                .delete(permissions::delete),
        )
        .route(
            "/v1/metadata/fields",
            get(fields::list).post(fields::create),
        )
        .route(
            "/v1/metadata/fields/{id}",
            get(fields::get)
                .patch(fields::update)
                .delete(fields::delete),
        )
        .route(
            "/v1/metadata/webhooks",
            get(webhooks::list).post(webhooks::create),
        )
        .route(
            "/v1/metadata/webhooks/{id}",
            get(webhooks::get)
                .patch(webhooks::update)
                .delete(webhooks::delete),
        )
        .with_state(state)
}

/// Honor `CHARTER_DISABLE_METADATA` (opt-out).
///
/// Unset — or any non-truthy value — means the routes are mounted. Truthy
/// values (matching the casing rules of `docs::disabled_from_env`) skip the
/// merge entirely, so an unmounted path falls through to the standard 404
/// handler.
#[must_use]
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_METADATA").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}
