//! Assembles the routes: the `/v1/{resource}` handlers behind
//! [`resource_context`], the `/api/auth` surface, the health probes, and the
//! `/api/admin` surface plus the read-only ledger behind [`require_admin`].
//!
//! Registry CRUD is not mounted here — `server::metadata_router` ships ungated
//! so callers can add their own gate, which [`crate::registry_router`] does.
//!
//! Live `/v1` traffic is the full-parity records Tower service from
//! [`AppState::runtime`] ([`crate::handlers::records::records_router`] behind
//! [`resource_context`]).
//!
//! [`resource_context`]: crate::middleware::resource_context::resource_context
//! [`require_admin`]: crate::middleware::require_admin::require_admin
//! [`AppState::runtime`]: crate::state::AppState::runtime

use axum::Router;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use kernel::validation::{ErrorDocument, codes};

use crate::handlers::records::records_router;
use crate::handlers::{admin, auth, health};
use crate::http::JsonApiRespond;
use crate::middleware::require_admin::require_admin;
use crate::middleware::resource_context::resource_context;
use crate::state::AppState;

/// Assemble the core application router (see module docs for the gating rules).
pub fn router(state: AppState) -> Router {
    router_with_v1_extra(state, None)
}

/// Like [`router`], with an optional router merged under `/v1` ahead of the
/// records service (Resource MCP at `/v1/mcp`).
pub fn router_with_v1_extra(state: AppState, under_v1: Option<Router>) -> Router {
    let data_plane = Router::new()
        .merge(v1_runtime_router_with(&state, under_v1))
        .nest("/api/auth", auth::router().with_state(state.clone()));

    let control_plane = admin::router()
        .layer(from_fn_with_state(state.clone(), require_admin))
        .with_state(state.clone());

    // Health probes sit outside every auth/resource layer.
    Router::new()
        .merge(health::router(state.clone()))
        .merge(data_plane)
        .nest("/api/admin", control_plane)
        .nest("/registry", metadata_subtree(state))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// JSON:API 404, replacing axum's default empty `text/plain` body.
async fn not_found() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::NOT_FOUND.as_u16(),
        codes::NOT_FOUND,
        "Not Found",
        "route not found",
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

/// JSON:API 405 for an unsupported method on an existing route.
async fn method_not_allowed() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::METHOD_NOT_ALLOWED.as_u16(),
        codes::METHOD_NOT_ALLOWED,
        "Method Not Allowed",
        "method not allowed",
    )
    .into_response_with(StatusCode::METHOD_NOT_ALLOWED)
}

/// The admin-gated read-only `ledger` routes under `/registry`; registry
/// CRUD lives in [`crate::registry_router`].
fn metadata_subtree(state: AppState) -> Router {
    crate::handlers::ledger::routes::<AppState>()
        .layer(from_fn_with_state(state.clone(), require_admin))
        .with_state(state)
}

/// Relative-path `/v1` records tree for [`nest`] / [`Router::nest_service`].
///
/// Paths are relative to `/v1` so nesting does not double the prefix. Handlers
/// live in [`crate::handlers::records`]; the resource service stays in
/// `kernel::v1`. Attaches [`resource_context`] for cookie / principal resolution.
pub(crate) fn v1_records_service(state: AppState) -> Router {
    records_router(state.clone()).layer(from_fn_with_state(state, resource_context))
}

/// Mount [`AppState::runtime`] at `/v1` (full data-plane parity).
pub fn v1_runtime_router(state: &AppState) -> Router {
    v1_runtime_router_with(state, None)
}

/// Like [`v1_runtime_router`], optionally merging `under_v1` first so static
/// paths (e.g. Resource MCP at `/mcp` → `/v1/mcp`) beat `/{resource}`.
pub fn v1_runtime_router_with(state: &AppState, under_v1: Option<Router>) -> Router {
    let inner = under_v1.map_or_else(|| state.runtime(), |extra| extra.merge(state.runtime()));
    Router::new().nest("/v1", inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use kernel::validation::codes;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::{router, v1_runtime_router, v1_runtime_router_with};
    use crate::services::auth::AuthConfig;
    use crate::services::auth::oauth::OAuthProviders;
    use crate::state::AppState;

    /// `AuthConfig::from_env` reads env vars, which is unwanted in a unit
    /// test — build one by hand instead, mirroring the auth config's own
    /// `test_config` helper.
    fn test_auth_config() -> AuthConfig {
        AuthConfig {
            cookie_signing_key: vec![0; 64],
            token_signing_key: [0; 32],
            session_ttl: Duration::from_secs(60),
            access_token_ttl: Duration::from_secs(900),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            base_url: "http://localhost:3000".into(),
            trusted_origins: Vec::new(),
            password_policy: crate::services::auth::credentials::PasswordPolicy::default(),
            providers: OAuthProviders::default(),
            trusted_proxies: Vec::new(),
        }
    }

    /// A lazily-connecting pool performs no I/O until a query runs, so this
    /// never touches a real database. Short acquire timeout so a failed
    /// lookup in mount smoke tests returns quickly.
    fn test_state() -> AppState {
        let pg = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(50))
            .connect_lazy("postgres://u:p@127.0.0.1:1/never")
            .expect("connect_lazy never performs I/O");
        AppState::with_auth_config(kernel::db::Pool::Postgres(pg), test_auth_config())
    }

    async fn body_json(response: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        serde_json::from_slice(&bytes).expect("json body")
    }

    #[tokio::test]
    async fn unknown_route_is_jsonapi_404() {
        let app = router(test_state());

        let request = Request::builder()
            .method("GET")
            .uri("/api/auth/this-route-does-not-exist")
            .body(Body::empty())
            .expect("build request");
        let response = app.oneshot(request).await.expect("request completes");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/vnd.api+json")
        );
        let body = body_json(response).await;
        assert_eq!(body["errors"][0]["code"].as_str(), Some(codes::NOT_FOUND));
    }

    #[tokio::test]
    async fn wrong_method_is_jsonapi_405() {
        let app = router(test_state());

        // sign-up is POST-only.
        let request = Request::builder()
            .method("GET")
            .uri("/api/auth/sign-up/email")
            .body(Body::empty())
            .expect("build request");
        let response = app.oneshot(request).await.expect("request completes");

        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        let body = body_json(response).await;
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some(codes::METHOD_NOT_ALLOWED)
        );
    }

    /// `handlers::metadata::router` ships intentionally ungated — its module
    /// docs say the parent owns the guard, and `registry_router` is that
    /// guard. Enumerate every route it mounts (rather than spot-checking one)
    /// so a route added there without going through `registry_router` fails
    /// this test instead of shipping unauthenticated.
    #[tokio::test]
    async fn registry_router_requires_admin_on_every_route() {
        let id = "00000000-0000-0000-0000-000000000000";
        let mut routes: Vec<(&str, String)> = Vec::new();
        for resource in ["resources", "permissions", "fields", "webhooks"] {
            routes.push(("GET", format!("/registry/{resource}")));
            routes.push(("POST", format!("/registry/{resource}")));
            routes.push(("GET", format!("/registry/{resource}/{id}")));
            routes.push(("PATCH", format!("/registry/{resource}/{id}")));
            routes.push(("DELETE", format!("/registry/{resource}/{id}")));
        }
        routes.push(("GET", format!("/registry/resources/{id}/fields")));
        routes.push(("POST", format!("/registry/resources/{id}/fields")));
        routes.push(("GET", format!("/registry/resources/{id}/fields/{id}")));
        routes.push(("PATCH", format!("/registry/resources/{id}/fields/{id}")));
        routes.push(("DELETE", format!("/registry/resources/{id}/fields/{id}")));

        let app = crate::registry_router(test_state());
        for (method, path) in routes {
            let request = Request::builder()
                .method(method)
                .uri(&path)
                .body(Body::empty())
                .expect("build request");
            let response = app
                .clone()
                .oneshot(request)
                .await
                .expect("request completes");
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {path} should require admin, got {}",
                response.status()
            );
        }
    }

    /// The records Tower service mounts under `/v1`. With a lazy unreachable
    /// pool, resource lookup fails closed as 500 rather than the outer 404
    /// fallback — proving the nest matched.
    #[tokio::test]
    async fn v1_runtime_router_mounts_the_records_service() {
        let app = v1_runtime_router(&test_state());

        let request = Request::builder()
            .method("GET")
            .uri("/v1/widgets")
            .body(Body::empty())
            .expect("build request");
        let response = app.oneshot(request).await.expect("request completes");

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/vnd.api+json")
        );
    }

    #[tokio::test]
    async fn v1_mcp_static_path_beats_resource_param() {
        // A bare `/mcp` under `/v1` that 401s without a Bearer token — not the
        // records 500 from a failed resource lookup for name `mcp`.
        let under_v1 = Router::new().route(
            "/mcp",
            axum::routing::get(|| async { StatusCode::UNAUTHORIZED }),
        );
        let app = v1_runtime_router_with(&test_state(), Some(under_v1));

        let request = Request::builder()
            .method("GET")
            .uri("/v1/mcp")
            .body(Body::empty())
            .expect("build request");
        let response = app.oneshot(request).await.expect("request completes");

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn router_nests_v1_records_service_by_default() {
        let app = router(test_state());

        let request = Request::builder()
            .method("GET")
            .uri("/v1/widgets")
            .body(Body::empty())
            .expect("build request");
        let response = app.oneshot(request).await.expect("request completes");

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/vnd.api+json")
        );
    }
}
