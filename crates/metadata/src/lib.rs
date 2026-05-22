//! REST endpoints for managing the registry tables (`sn_resources`,
//! `sn_fields`, `sn_permissions`, `sn_webhooks`).
//!
//! Mount with [`router`], passing a `PgPool` for storage.

use axum::Router;
use axum::routing::get;
use sqlx::PgPool;

mod error;
mod fields;
mod inputs;
mod jsonapi;
mod permissions;
mod resources;
mod webhooks;

pub use error::ApiError;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
}

/// Build a router exposing CRUD over the four registry resources.
///
/// Routes:
///   - `/resources`       — POST, GET (list)
///   - `/resources/:id`   — GET, PATCH, DELETE
///   - `/fields`          — POST, GET (list, supports `?resource_id=`)
///   - `/fields/:id`      — GET, PATCH, DELETE
///   - `/permissions`     — POST, GET (list, supports `?resource_id=`, `?role=`)
///   - `/permissions/:id` — GET, PATCH, DELETE
///   - `/webhooks`        — POST, GET (list)
///   - `/webhooks/:id`    — GET, PATCH, DELETE
pub fn router(pool: PgPool) -> Router {
    Router::new()
        .route(
            "/resources",
            get(resources::list).post(resources::create),
        )
        .route(
            "/resources/{id}",
            get(resources::get)
                .patch(resources::update)
                .delete(resources::delete),
        )
        .route("/fields", get(fields::list).post(fields::create))
        .route(
            "/fields/{id}",
            get(fields::get).patch(fields::update).delete(fields::delete),
        )
        .route(
            "/permissions",
            get(permissions::list).post(permissions::create),
        )
        .route(
            "/permissions/{id}",
            get(permissions::get)
                .patch(permissions::update)
                .delete(permissions::delete),
        )
        .route("/webhooks", get(webhooks::list).post(webhooks::create))
        .route(
            "/webhooks/{id}",
            get(webhooks::get)
                .patch(webhooks::update)
                .delete(webhooks::delete),
        )
        .with_state(AppState { pool })
}
