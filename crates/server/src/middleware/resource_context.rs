//! `resource_context` middleware: loads the targeted resource + the caller's
//! role-scoped permission, projects the allowed fields, and stashes a
//! [`ResourceContext`] + [`MiddlewarePrincipal`] on the request extensions for
//! the dynamic handlers/service.
//!
//! Ported from `crates/api/src/middleware/resource_context.rs`. It replaces the
//! former split `auth_middleware` + `resource_middleware` layers: this single
//! layer resolves the [`Principal`] itself (falling back to anonymous), decides
//! the caller's `Action` from the HTTP verb, picks the `(role, action)`
//! permission row, and stashes a `ResourceContext` for the downstream handler.

use std::collections::HashMap;

use axum::extract::{FromRequestParts, MatchedPath, Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use db::Resources;
use validation::ErrorDocument;

use crate::context::{Action, ResourceContext};
use crate::handlers::auth::principal::Principal;
use crate::services::resource::{pick_permission, project_fields};
use crate::state::AppState;

/// Load the resource named by the `resource` path param along with its fields
/// and permissions, decide the caller's `Action` from the HTTP verb, pick the
/// `(role, action)` permission row for the current principal, and stash a
/// `ResourceContext` on the request for the downstream handler to consume.
///
/// Path params are extracted as a map so the same layer can sit in front of
/// both `/v1/{resource}` and `/v1/{resource}/{id}` — a single-typed `Path`
/// extractor errors when the matched route has more than one parameter.
pub(crate) async fn resource_context(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(resource_param) = params.get("resource") else {
        return internal_error("resource path parameter missing");
    };

    let Some(mut action) = Action::from_method(req.method()) else {
        return ErrorDocument::single(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "Method Not Allowed",
            "method not allowed",
        )
        .into_response_with(StatusCode::METHOD_NOT_ALLOWED);
    };

    // The `/v1/{resource}/import` route is mounted as `POST` (so the verb
    // → action map gives `Create`), but bulk imports need their own
    // permission row. Override based on the matched route pattern, not the
    // raw URI, so trailing slashes or query strings don't fool us.
    if req.method() == Method::POST {
        if let Some(matched) = req.extensions().get::<MatchedPath>() {
            if matched.as_str().ends_with("/import") {
                action = Action::Import;
            }
        }
    }

    let resources = Resources::new(state.db());
    let loaded = match resources.find(resource_param).await {
        Ok(Some(loaded)) => loaded,
        Ok(None) => {
            return ErrorDocument::single(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "Not Found",
                format!("resource `{resource_param}` does not exist"),
            )
            .into_response_with(StatusCode::NOT_FOUND);
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_param, "resource lookup failed");
            return internal_error("failed to load resource");
        }
    };

    if !loaded.resource.enabled {
        return ErrorDocument::single(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "Not Found",
            format!("resource `{resource_param}` does not exist"),
        )
        .into_response_with(StatusCode::NOT_FOUND);
    }

    // Resolve the caller's role. A missing/invalid Principal is treated as
    // anonymous and only allowed when the resource opts in. The auth error
    // itself is logged here — without this, an unknown bearer disappears
    // into `.ok()` and the caller only sees a generic 401.
    let (mut parts, body) = req.into_parts();
    let principal = match Principal::from_request_parts(&mut parts, &state).await {
        Ok(p) => Some(p),
        Err(err) => {
            tracing::warn!(
                resource = %resource_param,
                action = action.as_str(),
                auth.error = %err,
                "principal resolution failed; falling back to anonymous",
            );
            None
        }
    };
    req = Request::from_parts(parts, body);

    let role = principal
        .as_ref()
        .and_then(|p| p.user().role.clone())
        .unwrap_or_else(|| "anonymous".to_owned());

    if principal.is_none() && !loaded.resource.allow_anonymous_access {
        tracing::warn!(
            resource = %resource_param,
            action = action.as_str(),
            "rejecting unauthenticated request to resource that disallows anonymous access",
        );
        return ErrorDocument::single(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "Unauthorized",
            "authentication required",
        )
        .into_response_with(StatusCode::UNAUTHORIZED);
    }

    let Some(permission) = pick_permission(&loaded.permissions, &role, action) else {
        return ErrorDocument::single(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "Forbidden",
            format!(
                "role `{role}` may not {} `{resource_param}`",
                action.as_str()
            ),
        )
        .into_response_with(StatusCode::FORBIDDEN);
    };

    let allowed_fields = project_fields(&loaded.fields, &permission.fields);

    // Stash the resolved Principal so downstream handlers (e.g. import) can
    // read it without re-running extraction. `None` carries through for
    // anonymous-allowed resources.
    req.extensions_mut().insert(MiddlewarePrincipal(principal));

    req.extensions_mut().insert(ResourceContext {
        resource: loaded.resource,
        action,
        role,
        allowed_fields,
        filters: permission.filters.clone(),
        checks: permission.checks.clone(),
    });

    next.run(req).await
}

/// Newtype wrapper so `Extension<MiddlewarePrincipal>` is the canonical way
/// for handlers to read the principal stashed by `resource_context`. Wrapping
/// keeps the extension keyed on a type local to this crate (rather than the
/// generic `Option<Principal>` which could collide with future middleware).
#[derive(Clone)]
pub(crate) struct MiddlewarePrincipal(pub Option<Principal>);

fn internal_error(detail: &'static str) -> Response {
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        "Internal Server Error",
        detail,
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}
