//! `OpenAPI` document endpoints (`/openapi.json`, `/openapi.yaml`), mounted
//! at the root outside the auth/resource middleware layers.
//!
//! This is just the HTTP shell; spec generation lives in the `openapi` crate.
//! The spec is rebuilt on every request (uncached) since the underlying
//! registry queries are cheap and edits should show up immediately.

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

/// Builds the `OpenAPI` router, mountable via `.merge` on the main app router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/openapi.json", get(json))
        .route("/openapi.yaml", get(yaml))
        .with_state(state)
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
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
    mut parts: Parts,
) -> Response {
    match build(&state, &params, &mut parts).await {
        Ok(spec) => json_response(&spec),
        Err(resp) => resp,
    }
}

async fn yaml(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
    mut parts: Parts,
) -> Response {
    match build(&state, &params, &mut parts).await {
        Ok(spec) => yaml_response(&spec),
        Err(resp) => resp,
    }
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
