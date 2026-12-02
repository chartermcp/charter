//! `OpenAPI` document endpoints (`/openapi.json`, `/openapi.yaml`) and the
//! RFC 9727 API catalog (`/.well-known/api-catalog`), mounted at the root
//! outside the auth/resource middleware layers.
//!
//! This is just the HTTP shell; spec generation lives in the `openapi` crate.
//! The spec is rebuilt on every request (uncached) since the underlying
//! registry queries are cheap and edits should show up immediately. The
//! catalog is a static linkset: it points at those documents and does not
//! query the registry.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use kernel::db::{Permissions, PermissionsFilter, ResourceFields, ResourceFieldsFilter, Resources};
use serde_json::Value;

use crate::middleware::require_admin::unauthorized;
use crate::state::AppState;

/// Query-param flag toggled by `?registry=true`; any other value is off.
const REGISTRY_FLAG: &str = "registry";

/// RFC 9727 profile parameter. Tells a client this linkset is an API catalog.
const API_CATALOG_CONTENT_TYPE: &str =
    "application/linkset+json; profile=\"https://www.rfc-editor.org/info/rfc9727\"";

/// `Link` header for `GET` and `HEAD`. A relative target resolves against
/// the request URI, so the header does not depend on `CHARTER_BASE_URL`.
const API_CATALOG_LINK: &str = "</.well-known/api-catalog>; rel=\"api-catalog\"";

/// Companion documents the catalog may advertise.
///
/// Each flag is set only when that route is mounted, so the linkset never
/// points at a path this process will 404.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CatalogCompanions {
    /// `/docs` is mounted.
    pub docs: bool,
    /// `/llms.txt` is mounted.
    pub llms: bool,
}

#[derive(Clone)]
struct OpenApiState {
    app: AppState,
    companions: CatalogCompanions,
}

/// Builds the `OpenAPI` router, including `/.well-known/api-catalog`.
///
/// Companion links follow `CHARTER_DISABLE_DOCS` and `CHARTER_DISABLE_LLMS`.
pub fn router(state: AppState) -> Router {
    router_with(
        state,
        CatalogCompanions {
            docs: !docs::disabled_from_env(),
            llms: !docs::llms_disabled_from_env(),
        },
    )
}

/// Same routes as [`router`]. `companions` decides whether the catalog
/// links `/docs` and `/llms.txt`.
pub(crate) fn router_with(state: AppState, companions: CatalogCompanions) -> Router {
    Router::new()
        .route("/openapi.json", get(json))
        .route("/openapi.yaml", get(yaml))
        .route("/.well-known/api-catalog", get(api_catalog))
        .with_state(OpenApiState {
            app: state,
            companions,
        })
}

/// Whether `CHARTER_DISABLE_OPENAPI` opts out of mounting the endpoints.
#[must_use]
pub fn disabled_from_env() -> bool {
    std::env::var("CHARTER_DISABLE_OPENAPI").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

async fn json(
    State(state): State<OpenApiState>,
    Query(params): Query<HashMap<String, String>>,
    mut parts: Parts,
) -> Response {
    match build(&state.app, &params, &mut parts).await {
        Ok(spec) => json_response(&spec),
        Err(resp) => resp,
    }
}

async fn yaml(
    State(state): State<OpenApiState>,
    Query(params): Query<HashMap<String, String>>,
    mut parts: Parts,
) -> Response {
    match build(&state.app, &params, &mut parts).await {
        Ok(spec) => yaml_response(&spec),
        Err(resp) => resp,
    }
}

async fn api_catalog(State(state): State<OpenApiState>) -> Response {
    let document = catalog_document(&state.app.auth().config().base_url, state.companions);
    catalog_response(&document)
}

/// RFC 9727 linkset. `anchor` is the `/v1` API. `service-desc` (RFC 8631)
/// points at the `OpenAPI` documents. Docs and `/llms.txt` are included only
/// when those routes are mounted.
fn catalog_document(base_url: &str, companions: CatalogCompanions) -> Value {
    let mut entry = serde_json::json!({
        "anchor": abs(base_url, "/v1"),
        "service-desc": [
            {
                "href": abs(base_url, "/openapi.json"),
                "type": "application/json"
            },
            {
                "href": abs(base_url, "/openapi.yaml"),
                "type": "text/yaml"
            }
        ]
    });
    if companions.docs {
        entry["service-doc"] = serde_json::json!([
            {
                "href": abs(base_url, "/docs"),
                "type": "text/html"
            }
        ]);
    }
    if companions.llms {
        entry["service-meta"] = serde_json::json!([
            {
                "href": abs(base_url, "/llms.txt"),
                "type": "text/plain"
            }
        ]);
    }
    serde_json::json!({ "linkset": [entry] })
}

fn abs(base_url: &str, path: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        path.to_owned()
    } else {
        format!("{base}{path}")
    }
}

fn catalog_response(document: &Value) -> Response {
    let Ok(bytes) = serde_json::to_vec(document) else {
        return internal_error("api catalog serialize failed");
    };
    let mut resp = Response::new(Body::from(bytes));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(API_CATALOG_CONTENT_TYPE),
    );
    headers.insert(header::LINK, HeaderValue::from_static(API_CATALOG_LINK));
    resp
}

// The error is an already-rendered `Response`, which the caller hands straight
// back to axum. Boxing it would only be unboxed one line later.
#[allow(clippy::result_large_err)]
async fn build(
    state: &AppState,
    params: &HashMap<String, String>,
    parts: &mut Parts,
) -> Result<Value, Response> {
    let include_registry = params
        .get(REGISTRY_FLAG)
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"));

    // The base spec stays public (probes, client generators), but
    // `?registry=true` documents the admin-only `/registry/*` path
    // shapes, so that variant needs the same credential the routes
    // themselves require.
    if include_registry
        && state
            .control_plane_auth()
            .resolve(parts, state)
            .await
            .is_err()
    {
        return Err(unauthorized());
    }

    let db = state.db();
    let resources = Resources::new(Arc::clone(&db))
        .list()
        .await
        .map_err(|err| internal_error(&format!("failed to list resources: {err}")))?;
    let fields = ResourceFields::new(Arc::clone(&db))
        .list(ResourceFieldsFilter::default())
        .await
        .map_err(|err| internal_error(&format!("failed to list fields: {err}")))?;
    let permissions = Permissions::new(db)
        .list(PermissionsFilter::default())
        .await
        .map_err(|err| internal_error(&format!("failed to list permissions: {err}")))?;

    Ok(openapi::build_spec(
        &resources,
        &fields,
        &permissions,
        include_registry,
    ))
}

fn json_response(value: &Value) -> Response {
    let mut resp = Response::new(Body::from(openapi::to_json_bytes(value)));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp
}

/// Uses `text/yaml` rather than `application/yaml` so browsers display it
/// inline instead of downloading it.
fn yaml_response(value: &Value) -> Response {
    let mut resp = Response::new(Body::from(openapi::to_yaml_string(value)));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/yaml; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    resp
}

fn internal_error(detail: &str) -> Response {
    tracing::error!(error = %detail, "openapi build failed");
    let mut resp = Response::new(Body::from("openapi build failed"));
    *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use super::{
        API_CATALOG_CONTENT_TYPE, API_CATALOG_LINK, CatalogCompanions, catalog_document,
        router_with,
    };
    use crate::services::auth::AuthConfig;
    use crate::services::auth::oauth::OAuthProviders;
    use crate::state::AppState;

    fn companions(docs: bool, llms: bool) -> CatalogCompanions {
        CatalogCompanions { docs, llms }
    }

    #[test]
    fn catalog_links_both_openapi_documents_and_trims_the_base() {
        let doc = catalog_document("http://localhost:3000/", companions(false, false));
        let entry = &doc["linkset"][0];
        assert_eq!(entry["anchor"], "http://localhost:3000/v1");
        let desc = entry["service-desc"].as_array().unwrap();
        assert_eq!(desc.len(), 2);
        assert_eq!(desc[0]["href"], "http://localhost:3000/openapi.json");
        assert_eq!(desc[0]["type"], "application/json");
        assert_eq!(desc[1]["href"], "http://localhost:3000/openapi.yaml");
        assert_eq!(desc[1]["type"], "text/yaml");
        assert!(entry.get("service-doc").is_none());
        assert!(entry.get("service-meta").is_none());
    }

    #[test]
    fn catalog_includes_docs_and_llms_only_when_those_routes_are_mounted() {
        let doc = catalog_document("http://example.test", companions(true, true));
        let entry = &doc["linkset"][0];
        assert_eq!(entry["service-doc"][0]["href"], "http://example.test/docs");
        assert_eq!(entry["service-doc"][0]["type"], "text/html");
        assert_eq!(
            entry["service-meta"][0]["href"],
            "http://example.test/llms.txt"
        );
        assert_eq!(entry["service-meta"][0]["type"], "text/plain");
    }

    fn test_state() -> AppState {
        let pg = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(50))
            .connect_lazy("postgres://u:p@127.0.0.1:1/never")
            .expect("connect_lazy never performs I/O");
        AppState::with_auth_config(
            kernel::db::Pool::new(pg),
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
            },
        )
    }

    #[tokio::test]
    async fn api_catalog_is_public_and_head_carries_the_link_header() {
        let app = router_with(test_state(), companions(true, false));

        let get = Request::builder()
            .method("GET")
            .uri("/.well-known/api-catalog")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(get).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some(API_CATALOG_CONTENT_TYPE)
        );
        assert_eq!(
            response
                .headers()
                .get(header::LINK)
                .and_then(|v| v.to_str().ok()),
            Some(API_CATALOG_LINK)
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["linkset"][0]["service-desc"][0]["href"],
            "http://localhost:3000/openapi.json"
        );
        assert_eq!(
            body["linkset"][0]["service-doc"][0]["href"],
            "http://localhost:3000/docs"
        );
        assert!(body["linkset"][0].get("service-meta").is_none());

        let head = Request::builder()
            .method("HEAD")
            .uri("/.well-known/api-catalog")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(head).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::LINK)
                .and_then(|v| v.to_str().ok()),
            Some(API_CATALOG_LINK)
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(bytes.len(), 0);
    }
}
