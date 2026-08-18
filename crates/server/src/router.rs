//! Assembles the routes: the `/v1/{resource}` handlers behind
//! [`resource_context`], the `/api/auth` and `/api/admin` surfaces, the health
//! probes, and the read-only ledger behind [`require_admin`].
//!
//! Registry CRUD is not mounted here — `server::metadata_router` ships ungated
//! so callers can add their own gate, which [`crate::registry_router`] does.
//!
//! [`resource_context`]: crate::middleware::resource_context::resource_context
//! [`require_admin`]: crate::middleware::require_admin::require_admin

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{delete, get, patch, post, put};
use validation::ErrorDocument;

use crate::handlers::{admin, auth, health, records};
use crate::middleware::require_admin::require_admin;
use crate::middleware::resource_context::resource_context;
use crate::state::AppState;

/// CSV import bodies hold an entire resource's rows in one request, so they
/// legitimately run larger than a JSON write; capped well below "unbounded"
/// but generous enough for a large bulk import.
const IMPORT_BODY_LIMIT: usize = 25 * 1024 * 1024;

/// Assemble the core application router (see module docs for the gating rules).
pub fn router(state: AppState) -> Router {
    let v1 = Router::new()
        .route("/v1/{resource}", get(records::index))
        .route("/v1/{resource}", post(records::store))
        .route(
            "/v1/{resource}/import",
            post(records::import).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route("/v1/{resource}/{id}", get(records::show))
        .route("/v1/{resource}/{id}", put(records::replace))
        .route("/v1/{resource}/{id}", patch(records::update))
        .route("/v1/{resource}/{id}", delete(records::destroy))
        .layer(from_fn_with_state(state.clone(), resource_context))
        .with_state(state.clone());

    let data_plane = Router::new()
        .merge(v1)
        .nest("/api/auth", auth::router().with_state(state.clone()));

    // The control plane's own surface. Each route carries its own gate rather
    // than sharing a layer with the data plane, and `dev-token` is present only
    // when a dev issuer exists to sign for it.
    let control_plane = admin::router(&state).with_state(state.clone());

    // Health probes sit outside every auth/resource layer.
    Router::new()
        .merge(health::router(state.clone()))
        .merge(data_plane)
        .nest("/api/admin", control_plane)
        .nest("/v1/metadata", metadata_subtree(state))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
}

/// JSON:API 404, replacing axum's default empty `text/plain` body.
async fn not_found() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
        "Not Found",
        "route not found",
    )
    .into_response_with(StatusCode::NOT_FOUND)
}

/// JSON:API 405 for an unsupported method on an existing route.
async fn method_not_allowed() -> impl IntoResponse {
    ErrorDocument::single(
        StatusCode::METHOD_NOT_ALLOWED,
        "METHOD_NOT_ALLOWED",
        "Method Not Allowed",
        "method not allowed",
    )
    .into_response_with(StatusCode::METHOD_NOT_ALLOWED)
}

/// The admin-gated read-only `ledger` routes under `/v1/metadata`; registry
/// CRUD lives in [`crate::registry_router`].
fn metadata_subtree(state: AppState) -> Router {
    ledger::routes::<AppState>()
        .layer(from_fn_with_state(state.clone(), require_admin))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::Value;
    use tower::ServiceExt;

    use super::router;
    use crate::services::auth::AuthConfig;
    use crate::services::auth::oauth::OAuthProviders;
    use crate::state::AppState;

    /// `AuthConfig::from_env` reads env vars, which is unwanted in a unit
    /// test — build one by hand instead, mirroring the auth config's own
    /// `test_config` helper.
    fn test_auth_config() -> AuthConfig {
        AuthConfig {
            cookie_signing_key: vec![0; 64],
            session_ttl: Duration::from_secs(60),
            cookie_secure: false,
            email_password_enabled: true,
            require_email_verification: false,
            default_role: "user".into(),
            base_url: "http://localhost:3000".into(),
            trusted_origins: Vec::new(),
            password_policy: credentials::PasswordPolicy::default(),
            providers: OAuthProviders::default(),
            trusted_proxies: Vec::new(),
        }
    }

    /// A lazily-connecting pool performs no I/O until a query runs, so this
    /// never touches a real database.
    fn test_state() -> AppState {
        let pool = db::Pool::connect_lazy("postgres://u:p@127.0.0.1:1/never")
            .expect("connect_lazy never performs I/O");
        AppState::with_auth_config(pool, test_auth_config())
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
        assert_eq!(body["errors"][0]["code"].as_str(), Some("NOT_FOUND"));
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
            Some("METHOD_NOT_ALLOWED")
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
            routes.push(("GET", format!("/v1/metadata/{resource}")));
            routes.push(("POST", format!("/v1/metadata/{resource}")));
            routes.push(("GET", format!("/v1/metadata/{resource}/{id}")));
            routes.push(("PATCH", format!("/v1/metadata/{resource}/{id}")));
            routes.push(("DELETE", format!("/v1/metadata/{resource}/{id}")));
        }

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
}
