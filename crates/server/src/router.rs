//! Route assembly: wires the resource CRUD handlers behind the auth and
//! resource-resolution middleware layers.
//!
//! Layer ordering note: axum's `Router::layer` wraps outward with each call,
//! so the *last* `.layer()` added is outermost and runs *first* at request
//! time (verified against axum 0.8's actual behavior — this is the opposite
//! of `tower::ServiceBuilder`'s convention). `resource_middleware` depends on
//! `auth_middleware` having already inserted an [`AuthUser`] extension (it
//! returns `Forbidden` when one is absent and the resource disallows
//! anonymous access), so `resource_middleware` is attached first (innermost)
//! and `auth_middleware` last (outermost) to guarantee auth runs before
//! resource resolution.
//!
//! [`AuthUser`]: crate::middleware::auth::AuthUser

use axum::routing::{delete, get};
use axum::{Router, middleware};

use crate::handlers::records;
use crate::middleware::auth::auth_middleware;
use crate::middleware::resource::resource_middleware;
use crate::state::AppState;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/{resource}", get(records::index))
        .route("/{resource}/{id}", get(records::show))
        .route("/{resource}/{id}", delete(records::destroy))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resource_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .with_state(state)
}
