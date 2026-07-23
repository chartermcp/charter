//! `OpenAPI` document endpoints (`/openapi.json`, `/openapi.yaml`). Mounted at
//! the root by [`crate::Server`], outside the auth/resource middleware layers,
//! and toggled by the `--no-openapi` flag plus [`disabled_from_env`].
//!
//! The heavy lifting (spec generation, YAML serialization) lives in the
//! `openapi` crate; this module is just the HTTP shell — it loads the
//! registry tables, hands them to [`openapi::build_spec`], and writes the
//! result back with the right content-type. The row loading mirrors
//! `crates/docs/src/load.rs`, which feeds the same spec to the docs site.
//!
//! The spec is rebuilt on every request rather than cached: `Resources::list`
//! / `Fields::list` / `Permissions::list` are each a single short query, so
//! a fresh spec costs a handful of round-trips and changes show up
//! immediately when registry rows are edited.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use db::{Fields, FieldsFilter, Permissions, PermissionsFilter, Resources};
use serde_json::Value;

use crate::state::AppState;

/// Query-param flag toggled by `?registry=true`. Any other value (including
/// `false`) is treated as off so the canonical "show me everything" call
/// is the literal documented form.
const REGISTRY_FLAG: &str = "registry";

/// Build the `OpenAPI` router. Owns its full paths so the composition root can
/// `.merge` it alongside the API router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/openapi.json", get(json))
        .route("/openapi.yaml", get(yaml))
        .with_state(state)
}

/// Honor `CHARTER_DISABLE_OPENAPI` (opt-out).
///
/// Unset — or any non-truthy value — means the endpoints are mounted. Truthy
/// values (matching the casing rules of `docs::disabled_from_env`) skip the
/// merge entirely, so an unmounted path falls through to the standard 404
/// handler.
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
) -> Response {
    match build(&state, &params).await {
        Ok(spec) => json_response(&spec),
        Err(resp) => resp,
    }
}

async fn yaml(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    match build(&state, &params).await {
        Ok(spec) => yaml_response(&spec),
        Err(resp) => resp,
    }
}

async fn build(state: &AppState, params: &HashMap<String, String>) -> Result<Value, Response> {
    let include_registry = params
        .get(REGISTRY_FLAG)
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"));

    let db = state.db();
    let resources = Resources::new(Arc::clone(&db))
        .list()
        .await
        .map_err(|err| internal_error(&format!("failed to list resources: {err}")))?;
    let fields = Fields::new(Arc::clone(&db))
        .list(FieldsFilter::default())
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

/// `text/yaml` rather than the RFC 9512 `application/yaml`: browsers have no
/// renderer for the `application/*` form and save it to disk instead, while
/// `text/*` (minus a small blocklist that YAML isn't on) is displayed inline as
/// plain text. `Content-Disposition: inline` restates that for anything that
/// sniffs the type differently.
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
