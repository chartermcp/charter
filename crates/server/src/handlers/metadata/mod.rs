//! The `/registry` registry plane: CRUD over the `resources`, `fields`,
//! `permissions`, and `webhooks` tables. Toggled by the `--no-registry` flag
//! plus [`disabled_from_env`].
//!
//! **This router is deliberately ungated** — no authentication or admin
//! check; the parent that merges it owns those guards.
//! [`crate::registry_router`] layers `require_admin` over it today.

pub(crate) mod error;
pub(crate) mod fields;
pub(crate) mod inputs;
pub(crate) mod jsonapi;
pub(crate) mod permissions;
pub(crate) mod resource_fields;
pub(crate) mod resources;
pub(crate) mod webhooks;

use axum::Router;
use axum::routing::get;

use crate::state::AppState;

/// Build the registry router; owns its full paths for `.merge`ing in.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/registry/resources",
            get(resources::list).post(resources::create),
        )
        .route(
            "/registry/resources/{resource}",
            get(resources::get)
                .patch(resources::update)
                .delete(resources::delete),
        )
        .route(
            "/registry/resources/{resource}/fields",
            get(resource_fields::list).post(resource_fields::attach),
        )
        .route(
            "/registry/resources/{resource}/fields/{field}",
            get(resource_fields::get)
                .patch(resource_fields::update)
                .delete(resource_fields::detach),
        )
        .route(
            "/registry/permissions",
            get(permissions::list).post(permissions::create),
        )
        .route(
            "/registry/permissions/{id}",
            get(permissions::get)
                .patch(permissions::update)
                .delete(permissions::delete),
        )
        .route("/registry/fields", get(fields::list).post(fields::create))
        .route(
            "/registry/fields/{id}",
            get(fields::get)
                .patch(fields::update)
                .delete(fields::delete),
        )
        .route(
            "/registry/webhooks",
            get(webhooks::list).post(webhooks::create),
        )
        .route(
            "/registry/webhooks/{id}",
            get(webhooks::get)
                .patch(webhooks::update)
                .delete(webhooks::delete),
        )
        .with_state(state)
}

/// Honor `CHARTER_DISABLE_REGISTRY` (opt-out). Truthy values skip the merge
/// entirely, so an unmounted path falls through to the standard 404 handler.
#[must_use]
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_REGISTRY").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}
