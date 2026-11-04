use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use kernel::db::{CreateSsoProvider, SsoProviders};
use kernel::validation::{Document, resource};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::types::{bad_request, not_found, require_org_manager, server_error};
use crate::handlers::auth::principal::Principal;
use crate::http::JsonApiRespond;
use crate::state::AppState;

pub(crate) async fn get(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    match SsoProviders::new(state.db()).get_for_org(org_id).await {
        Ok(Some(row)) => {
            let doc: Document<Value> = Document::new(resource(
                "sso_provider",
                row.id,
                json!({
                    "orgId": row.org_id,
                    "issuer": row.issuer,
                    "clientId": row.client_id,
                    "domains": row.domains,
                    "enabled": row.enabled,
                }),
            ));
            doc.into_response_with(StatusCode::OK)
        }
        Ok(None) => not_found("sso provider"),
        Err(err) => server_error(&err),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertSsoBody {
    issuer: String,
    #[serde(rename = "clientId")]
    client_id: String,
    #[serde(rename = "clientSecret")]
    client_secret: String,
    domains: Vec<String>,
    enabled: Option<bool>,
}

pub(crate) async fn upsert(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
    Json(body): Json<UpsertSsoBody>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    let issuer = body.issuer.trim().to_owned();
    let client_id = body.client_id.trim().to_owned();
    let client_secret = body.client_secret.trim().to_owned();
    if issuer.is_empty() || client_id.is_empty() || client_secret.is_empty() {
        return bad_request("issuer, clientId, and clientSecret are required");
    }
    let domains: Vec<String> = body
        .domains
        .into_iter()
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    let enabled = body.enabled.unwrap_or(false);
    if enabled && domains.is_empty() {
        return bad_request("at least one email domain is required when sso is enabled");
    }
    match SsoProviders::new(state.db())
        .upsert(CreateSsoProvider {
            org_id,
            issuer,
            client_id,
            client_secret,
            domains,
            enabled,
        })
        .await
    {
        Ok(row) => {
            let doc: Document<Value> = Document::new(resource(
                "sso_provider",
                row.id,
                json!({
                    "orgId": row.org_id,
                    "issuer": row.issuer,
                    "clientId": row.client_id,
                    "domains": row.domains,
                    "enabled": row.enabled,
                }),
            ));
            doc.into_response_with(StatusCode::OK)
        }
        Err(err) => server_error(&err),
    }
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    principal: Principal,
    Path(org_id): Path<Uuid>,
) -> axum::response::Response {
    if let Err(resp) = require_org_manager(&state, &principal, org_id, true).await {
        return *resp;
    }
    match SsoProviders::new(state.db()).delete_for_org(org_id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => not_found("sso provider"),
        Err(err) => server_error(&err),
    }
}

use axum::response::IntoResponse;
