//! `resource_context` middleware: loads the targeted resource + the caller's
//! role-scoped permission, projects the allowed fields, and stashes a
//! [`ResourceContext`] + [`MiddlewarePrincipal`] on the request extensions
//! for the dynamic handlers/service. Resolves the [`Principal`] itself
//! (falling back to anonymous) and decides the `Action` from the HTTP verb.

use std::collections::HashMap;

use axum::extract::{FromRequestParts, MatchedPath, Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use db::Resources;
use otel::AuthMethod;
use validation::ErrorDocument;

use crate::context::{Action, ResourceContext};
use crate::handlers::auth::principal::Principal;
use crate::services::resource::{pick_permission, project_fields};
use crate::state::AppState;

/// Load the resource named by the `resource` path param, pick the
/// `(role, action)` permission row, and stash a `ResourceContext` for the
/// downstream handler. Path params are extracted as a map so the same layer
/// works for both `/v1/{resource}` and `/v1/{resource}/{id}` — a
/// single-typed `Path` extractor errors on more than one parameter.
pub(crate) async fn resource_context(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(resource_param) = params.get("resource") else {
        return internal_error("resource path parameter missing");
    };

    // Captured before `req` is consumed/rebuilt below.
    let route_template = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned());

    let Some(mut action) = Action::from_method(req.method()) else {
        return ErrorDocument::single(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "Method Not Allowed",
            "method not allowed",
        )
        .into_response_with(StatusCode::METHOD_NOT_ALLOWED);
    };

    // Override based on the matched route pattern, not the raw URI, so
    // trailing slashes or query strings don't fool us.
    if req.method() == Method::POST
        && route_template
            .as_deref()
            .is_some_and(|t| t.ends_with("/import"))
    {
        action = Action::Import;
    }

    let loaded = match load_resource(&state, resource_param).await {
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

    // Fill the otel route override so every early return below still gets a
    // bounded-cardinality `http.route` (e.g. `/v1/users/{id}`).
    if let Some(template) = &route_template {
        let substituted = substitute_resource(template, &loaded.resource.name);
        if let Some(route_override) = req.extensions().get::<otel::RouteOverride>() {
            drop(route_override.0.set(substituted));
        }
    }
    let scope = state.telemetry().current();
    scope.resource(&loaded.resource.name);
    scope.action(action.as_str());
    scope.has_record_id(params.contains_key("id"));

    if !loaded.resource.enabled {
        return ErrorDocument::single(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "Not Found",
            format!("resource `{resource_param}` does not exist"),
        )
        .into_response_with(StatusCode::NOT_FOUND);
    }

    // A missing/invalid Principal is treated as anonymous; logged here so an
    // unknown bearer doesn't silently disappear into a generic 401.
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

    scope.user_role(&role);
    scope.auth_method(auth_method_of(principal.as_ref()));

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

    scope.has_filters(permission.filters.is_some());

    let allowed_fields = project_fields(&loaded.fields, &permission.fields);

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

/// Canonical `Extension` type for handlers to read the principal stashed by
/// `resource_context`.
#[derive(Clone)]
pub(crate) struct MiddlewarePrincipal(pub Option<Principal>);

/// Read-through cache lookup in front of `db::Resources::find`. On a miss,
/// falls back to `find` and populates the cache; `Ok(None)` is deliberately
/// never cached — see `middleware::resource_cache`.
async fn load_resource(
    state: &AppState,
    resource_param: &str,
) -> db::Result<Option<db::ResourceWithRelations>> {
    let cache = state.resource_cache();
    if let Some(cached) = cache.get(resource_param).await {
        return Ok(Some(cached));
    }

    let loaded = Resources::new(state.db()).find(resource_param).await?;
    if let Some(loaded) = &loaded {
        cache
            .insert(resource_param.to_owned(), loaded.clone())
            .await;
    }
    Ok(loaded)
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

/// Rebuild the matched axum route template with the concrete resource name
/// substituted for the `{resource}` segment, e.g. `/v1/{resource}/{id}` +
/// `users` -> `/v1/users/{id}`. Cardinality stays bounded because resource
/// names come from the schema registry, not arbitrary request input.
fn substitute_resource(template: &str, resource: &str) -> String {
    /// Named rather than inlined so clippy doesn't mistake the braces for a
    /// formatting-macro argument.
    const RESOURCE_SEGMENT: &str = "{resource}";
    template.replace(RESOURCE_SEGMENT, resource)
}

/// How the resolved [`Principal`] authenticated, for the `charter.auth.method`
/// span attribute. Classifies the *credential*, not the authorization outcome.
pub(crate) const fn auth_method_of(principal: Option<&Principal>) -> AuthMethod {
    match principal {
        Some(Principal::Session { .. }) => AuthMethod::Session,
        Some(Principal::ApiKey { .. }) => AuthMethod::ApiKey,
        None => AuthMethod::Anonymous,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::auth::{SessionRow, UserRow};
    use otel::AuthMethod;
    use uuid::Uuid;

    use super::{Principal, auth_method_of, substitute_resource};

    #[test]
    fn substitutes_the_resource_segment_in_a_bare_collection_route() {
        assert_eq!(substitute_resource("/v1/{resource}", "users"), "/v1/users");
    }

    #[test]
    fn substitutes_the_resource_segment_ahead_of_an_id_segment() {
        assert_eq!(
            substitute_resource("/v1/{resource}/{id}", "users"),
            "/v1/users/{id}"
        );
    }

    #[test]
    fn substitutes_the_resource_segment_in_the_import_route() {
        assert_eq!(
            substitute_resource("/v1/{resource}/import", "users"),
            "/v1/users/import"
        );
    }

    #[test]
    fn leaves_a_template_with_no_resource_segment_unchanged() {
        assert_eq!(substitute_resource("/healthz", "users"), "/healthz");
    }

    fn fake_user() -> UserRow {
        UserRow {
            id: Uuid::nil(),
            name: "Test User".to_owned(),
            email: "test@example.com".to_owned(),
            email_verified: true,
            image: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            role: Some("user".to_owned()),
            banned: None,
            ban_reason: None,
            ban_expires: None,
        }
    }

    #[test]
    fn no_principal_maps_to_anonymous() {
        assert_eq!(auth_method_of(None), AuthMethod::Anonymous);
    }

    #[test]
    fn session_principal_maps_to_session() {
        let principal = Principal::Session {
            user: fake_user(),
            session: SessionRow {
                id: Uuid::nil(),
                expires_at: Utc::now(),
                token: "token".to_owned(),
                created_at: Utc::now(),
                updated_at: Utc::now(),
                ip_address: None,
                user_agent: None,
                user_id: Uuid::nil(),
                impersonated_by: None,
            },
        };
        assert_eq!(auth_method_of(Some(&principal)), AuthMethod::Session);
    }

    #[test]
    fn api_key_principal_maps_to_api_key() {
        let principal = Principal::ApiKey {
            user: fake_user(),
            key_id: Uuid::nil(),
            permissions: None,
        };
        assert_eq!(auth_method_of(Some(&principal)), AuthMethod::ApiKey);
    }
}
