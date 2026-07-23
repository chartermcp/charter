//! Resource-resolution middleware: looks the `{resource}` path segment up in the
//! registry, enforces `enabled`/anonymous-access, and injects the [`db::ResourceRow`].

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::Request;
use axum::middleware::Next;
use axum::response::Response;

use crate::error::ApiError;
use crate::middleware::auth::AuthUser;
use crate::state::AppState;

pub(crate) async fn resource_middleware(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    mut request: Request<Body>,
    next: Next,
) -> Result<Response, ApiError> {
    let Some(resource_name) = params.get("resource") else {
        return Err(ApiError::NotFound);
    };

    let resources = db::Resources::new(state.db());
    let Some(found) = resources.find(resource_name).await? else {
        return Err(ApiError::NotFound);
    };
    let resource = found.resource;

    if !resource.enabled {
        return Err(ApiError::Forbidden);
    }

    if !resource.allow_anonymous_access {
        let authenticated = request
            .extensions()
            .get::<AuthUser>()
            .is_some_and(|user| !user.id.is_empty());
        if !authenticated {
            return Err(ApiError::Forbidden);
        }
    }

    // TODO: enforce per-role permission checks (db::Permissions) — the
    // prototype's role/permission join was non-functional and is
    // intentionally omitted here.

    request.extensions_mut().insert(resource);

    Ok(next.run(request).await)
}
