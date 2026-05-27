use std::collections::HashMap;

use auth::Principal;
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use db::{FieldRow, PermissionRow, Resources};
use serde_json::Value;
use validation::ErrorDocument;

use crate::AppState;
use crate::context::{Action, ResourceContext};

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

    let Some(action) = Action::from_method(req.method()) else {
        return ErrorDocument::single(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "Method Not Allowed",
            "method not allowed",
        )
        .into_response_with(StatusCode::METHOD_NOT_ALLOWED);
    };

    let resources = Resources::new(state.auth.pool.clone());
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

    // Resolve the caller's role. A missing/invalid Principal is treated as
    // anonymous and only allowed when the resource opts in. The auth error
    // itself is logged here — without this, an unknown bearer disappears
    // into `.ok()` and the caller only sees a generic 401.
    let (mut parts, body) = req.into_parts();
    let principal = match Principal::from_request_parts(&mut parts, &state.auth).await {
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

fn pick_permission<'a>(
    permissions: &'a [PermissionRow],
    role: &str,
    action: Action,
) -> Option<&'a PermissionRow> {
    permissions
        .iter()
        .find(|p| p.role == role && p.action == action.as_str())
}

/// Intersect the resource's field rows with the names listed in the
/// permission's `fields` jsonb array. A permission `fields` value that isn't
/// a JSON array (or is empty) yields an empty allowed set — "no fields
/// visible" — never "all fields visible."
fn project_fields(fields: &[FieldRow], permission_fields: &Value) -> Vec<FieldRow> {
    let Some(allowed) = permission_fields.as_array() else {
        return Vec::new();
    };
    let allowed_names: std::collections::HashSet<&str> =
        allowed.iter().filter_map(|v| v.as_str()).collect();
    fields
        .iter()
        .filter(|f| allowed_names.contains(f.name.as_str()))
        .cloned()
        .collect()
}

fn internal_error(detail: &'static str) -> Response {
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        "Internal Server Error",
        detail,
    )
    .into_response_with(StatusCode::INTERNAL_SERVER_ERROR)
}
