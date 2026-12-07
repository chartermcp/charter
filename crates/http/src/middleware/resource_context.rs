//! Loads the resource being addressed and the caller's permission on it, then
//! stashes both on the request for the handlers. Works out who is calling
//! (anonymous if nobody) and which action from the HTTP verb.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{MatchedPath, Path, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use database::db::Resources;
use kernel::validation::{ErrorDocument, codes};
use otel::AuthMethod;

use database::v1::{
    Action, Actor, DbFilterOutcome, RequestActor, ResourceContext, RowScope, filters_to_db, pick_permission,
    project_fields,
};

use crate::handlers::auth::principal::Principal;
use crate::http::JsonApiRespond;
use crate::middleware::resource_cache::LookupError;
use crate::services::auth::error::AuthError;
use crate::state::AppState;

/// Map an HTTP verb to the [`Action`] it authorizes, or `None` for verbs with
/// no CRUD mapping (HEAD, OPTIONS, …).
#[must_use]
const fn action_from_method(method: &Method) -> Option<Action> {
    Some(match *method {
        Method::GET => Action::Read,
        Method::POST => Action::Create,
        Method::PUT | Method::PATCH => Action::Update,
        Method::DELETE => Action::Delete,
        _ => return None,
    })
}

/// Resolve the resource and permission, and stash them for the handler.
///
/// Path params come out as a map so one layer covers both `/v1/{resource}` and
/// `/v1/{resource}/{id}`; a typed extractor rejects the second parameter.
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
    let route_template = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned());

    let Some(mut action) = action_from_method(req.method()) else {
        return ErrorDocument::single(
            StatusCode::METHOD_NOT_ALLOWED.as_u16(),
            codes::METHOD_NOT_ALLOWED,
            "Method Not Allowed",
            "method not allowed",
        )
        .into_response_with(StatusCode::METHOD_NOT_ALLOWED);
    };

    // Override based on the matched route pattern, not the raw URI, so
    // trailing slashes or query strings don't fool us.
    if req.method() == Method::POST && route_template.as_deref().is_some_and(|t| t.ends_with("/import")) {
        action = Action::Import;
    }

    let loaded = match load_resource(&state, resource_param).await {
        Ok(Some(loaded)) => loaded,
        Ok(None) => {
            return ErrorDocument::single(
                StatusCode::NOT_FOUND.as_u16(),
                codes::NOT_FOUND,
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

    match grant(&state, req.headers(), &loaded, action).await {
        Ok(authorized) => {
            scope.auth_method(authorized.auth_method);
            scope.user_role(&authorized.ctx.role);
            scope.has_filters(authorized.has_filters);
            req.extensions_mut().insert(RequestActor(authorized.actor.clone()));
            req.extensions_mut().insert(authorized.ctx);
            next.run(req).await
        }
        Err(err) => {
            if let Some(method) = err.auth_method {
                scope.auth_method(method);
            }
            if let Some(role) = err.role.as_deref() {
                scope.user_role(role);
            }
            grant_response(err.kind, resource_param, action)
        }
    }
}

/// A caller who passed the same checks the `/v1` middleware applies.
pub(crate) struct Authorized {
    pub ctx: ResourceContext,
    pub actor: Option<Actor>,
    pub auth_method: AuthMethod,
    pub has_filters: bool,
}

/// Why [`grant`] refused, plus the telemetry already known at that point.
pub(crate) struct GrantError {
    pub kind: GrantKind,
    pub auth_method: Option<AuthMethod>,
    pub role: Option<String>,
}

/// The refusal [`grant`] settled on. The HTTP wording matches the middleware
/// this was extracted from.
pub(crate) enum GrantKind {
    NotFound,
    ReadOnly,
    Credential(AuthError),
    Unauthenticated,
    NoRole,
    NoPermission { role: String },
    Internal,
}

/// Load `resource_param`, then apply enabled, read-only, credential, role, and
/// permission checks in that order.
pub(crate) async fn authorize(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    resource_param: &str,
    action: Action,
) -> Result<Authorized, GrantError> {
    let loaded = match load_resource(state, resource_param).await {
        Ok(Some(loaded)) => loaded,
        Ok(None) => {
            return Err(GrantError {
                kind: GrantKind::NotFound,
                auth_method: None,
                role: None,
            });
        }
        Err(err) => {
            tracing::error!(error = %err, resource = %resource_param, "resource lookup failed");
            return Err(GrantError {
                kind: GrantKind::Internal,
                auth_method: None,
                role: None,
            });
        }
    };
    grant(state, headers, &loaded, action).await
}

async fn grant(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    loaded: &database::db::ResourceWithRelations,
    action: Action,
) -> Result<Authorized, GrantError> {
    let resource_param = loaded.resource.name.as_str();
    if !loaded.resource.enabled {
        return Err(GrantError {
            kind: GrantKind::NotFound,
            auth_method: None,
            role: None,
        });
    }

    // `read_only` beats a matching permission row: create/update/delete/import
    // 403 even when the role is otherwise allowed. Before principal lookup so
    // a missing credential doesn't mask the lock as a generic 401.
    if loaded.resource.read_only && action != Action::Read {
        return Err(GrantError {
            kind: GrantKind::ReadOnly,
            auth_method: None,
            role: None,
        });
    }

    // Missing credentials may become anonymous when the resource allows it.
    // A present-but-invalid credential must 401 even then: anonymous read is
    // often broader than a restricted authenticated role, so an expired or
    // garbage token must not be rewritten as a different principal.
    let principal = match crate::handlers::auth::principal::principal_from_headers(state, headers).await {
        Ok(principal) => Some(principal),
        Err(AuthError::Unauthenticated) => None,
        Err(err) => {
            tracing::warn!(
                resource = %resource_param,
                action = action.as_str(),
                auth.error = %err,
                "rejecting invalid or expired credentials",
            );
            return Err(GrantError {
                kind: GrantKind::Credential(err),
                auth_method: None,
                role: None,
            });
        }
    };

    let auth_method = auth_method_of(principal.as_ref());

    // The anonymous grant belongs to callers with no credential at all, so the
    // gate is decided before any role is named: an authenticated identity with
    // a blank `role` must never fall through to `anonymous`.
    let role = match principal.as_ref() {
        None if loaded.resource.allow_anonymous_access => "anonymous".to_owned(),
        None => {
            tracing::warn!(
                resource = %resource_param,
                action = action.as_str(),
                "rejecting unauthenticated request to resource that disallows anonymous access",
            );
            return Err(GrantError {
                kind: GrantKind::Unauthenticated,
                auth_method: Some(auth_method),
                role: None,
            });
        }
        Some(principal) => {
            let Some(named) = principal.role().map(str::trim).filter(|role| !role.is_empty()) else {
                tracing::warn!(
                    resource = %resource_param,
                    action = action.as_str(),
                    "rejecting authenticated request from an identity with no role",
                );
                return Err(GrantError {
                    kind: GrantKind::NoRole,
                    auth_method: Some(auth_method),
                    role: None,
                });
            };
            named.to_owned()
        }
    };

    let actor = principal
        .as_ref()
        .map(crate::handlers::auth::actor::actor_from_principal);

    let Some(permission) = pick_permission(&loaded.permissions, &role, action) else {
        // Same self-row fallback as Resource MCP / ?include= planning.
        if action == Action::Read
            && let Some(actor_ref) = actor.as_ref()
            && let Some(ctx) = database::v1::auth_users_self_read_context(loaded, actor_ref.user_id, &role)
        {
            return Ok(Authorized {
                ctx,
                actor,
                auth_method,
                has_filters: true,
            });
        }
        return Err(GrantError {
            kind: GrantKind::NoPermission { role: role.clone() },
            auth_method: Some(auth_method),
            role: Some(role),
        });
    };

    let has_filters = permission.filters.is_some();
    let allowed_fields = project_fields(&loaded.fields, &permission.fields);
    // Resolved against every field on the resource, not just the readable ones:
    // a permission may scope on a column it doesn't expose.
    let row_scope = resolve_row_scope(permission.filters.as_ref(), principal.as_ref(), &loaded.fields);

    Ok(Authorized {
        ctx: ResourceContext {
            resource: loaded.resource.clone(),
            action,
            role,
            allowed_fields,
            row_scope,
            checks: permission.checks.clone(),
        },
        actor,
        auth_method,
        has_filters,
    })
}

fn grant_response(kind: GrantKind, resource_param: &str, action: Action) -> Response {
    match kind {
        GrantKind::NotFound => ErrorDocument::single(
            StatusCode::NOT_FOUND.as_u16(),
            codes::NOT_FOUND,
            "Not Found",
            format!("resource `{resource_param}` does not exist"),
        )
        .into_response_with(StatusCode::NOT_FOUND),
        GrantKind::ReadOnly => ErrorDocument::single(
            StatusCode::FORBIDDEN.as_u16(),
            codes::FORBIDDEN,
            "Forbidden",
            format!("resource `{resource_param}` is read-only"),
        )
        .into_response_with(StatusCode::FORBIDDEN),
        GrantKind::Credential(err) => err.into_response(),
        GrantKind::Unauthenticated => ErrorDocument::single(
            StatusCode::UNAUTHORIZED.as_u16(),
            codes::UNAUTHENTICATED,
            "Unauthorized",
            "authentication required",
        )
        .into_response_with(StatusCode::UNAUTHORIZED),
        GrantKind::NoRole => forbidden("authenticated identity has no role"),
        GrantKind::NoPermission { role } => {
            forbidden(format!("role `{role}` may not {} `{resource_param}`", action.as_str()))
        }
        GrantKind::Internal => internal_error("failed to load resource"),
    }
}

/// Translate the permission's `filters` into the SQL predicates every handler
/// will enforce, once per request.
fn resolve_row_scope(
    filters: Option<&serde_json::Value>,
    principal: Option<&Principal>,
    fields: &[database::db::ResourceField],
) -> RowScope {
    let actor = principal.map(crate::handlers::auth::actor::actor_from_principal);
    match filters_to_db(filters, actor.as_ref(), fields) {
        DbFilterOutcome::AllowAll => RowScope::AllowAll,
        DbFilterOutcome::MatchNone => RowScope::MatchNone,
        DbFilterOutcome::Filters(filters) => RowScope::Filters(filters),
    }
}

fn forbidden(detail: impl Into<String>) -> Response {
    ErrorDocument::single(StatusCode::FORBIDDEN.as_u16(), codes::FORBIDDEN, "Forbidden", detail)
        .into_response_with(StatusCode::FORBIDDEN)
}

/// Read-through cache lookup in front of `database::db::Resources::find`, deduping
/// concurrent misses on the same key — see `middleware::resource_cache`.
/// `Ok(None)` is deliberately never cached.
async fn load_resource(
    state: &AppState,
    resource_param: &str,
) -> Result<Option<database::db::ResourceWithRelations>, Arc<LookupError>> {
    let db = state.db();
    let key = resource_param.to_owned();
    match state
        .resource_cache()
        .get_or_fetch(
            resource_param.to_owned(),
            async move { Resources::new(db).find(&key).await },
        )
        .await
    {
        Ok(found) => Ok(Some(found)),
        Err(err) if matches!(err.as_ref(), LookupError::NotFound) => Ok(None),
        Err(err) => Err(err),
    }
}

fn internal_error(detail: &'static str) -> Response {
    ErrorDocument::single(
        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
        codes::INTERNAL_ERROR,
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
        Some(Principal::AccessToken { claims, .. }) => {
            crate::handlers::auth::principal::access_token_auth_method(claims)
        }
        None => AuthMethod::Anonymous,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use database::db::auth::{SessionRow, UserRow};
    use otel::AuthMethod;
    use uuid::Uuid;

    use super::{Principal, auth_method_of, substitute_resource};

    #[test]
    fn substitutes_the_resource_segment_in_a_bare_collection_route() {
        assert_eq!(substitute_resource("/v1/{resource}", "users"), "/v1/users");
    }

    #[test]
    fn substitutes_the_resource_segment_ahead_of_an_id_segment() {
        assert_eq!(substitute_resource("/v1/{resource}/{id}", "users"), "/v1/users/{id}");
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
            admin_since: None,
            token_version: 0,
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
        let principal = Principal::ApiKey { user: fake_user() };
        assert_eq!(auth_method_of(Some(&principal)), AuthMethod::ApiKey);
    }
}
