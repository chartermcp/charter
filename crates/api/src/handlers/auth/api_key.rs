//! `/api/auth/api-key` endpoints. Requires an authenticated principal (cookie
//! OR an existing api-key bearer) for every operation.
//!
//! - `POST   /api-key`        → mint a fresh key, return plaintext **once** (201)
//! - `GET    /api-key`        → list the caller's keys (no plaintext)
//! - `DELETE /api-key/{id}`   → revoke a key (also evicts the moka cache)

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, resource};

use crate::error::ApiError;
use crate::http::auth_inputs::{ApiKeySummary, CreateApiKeyRequest, JsonBody};
use crate::middleware::authenticate::Principal;
use crate::state::AppState;

/// POST /api-key
pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Principal,
    JsonBody(body): JsonBody<CreateApiKeyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let created = state
        .auth()
        .create_api_key(principal.user().id, &body)
        .await?;

    let summary = ApiKeySummary::from(created.row);
    let key_id = summary.id;

    // Plaintext is returned exactly once, in `meta` — the row only stores the
    // hash, so this is the user's only chance to copy it.
    let doc: Document<Value> = Document::new(resource("apiKey", key_id, &summary))
        .with_meta(json!({ "key": created.plaintext }));
    Ok(doc.into_response_with(StatusCode::CREATED))
}

/// GET /api-key
pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<impl IntoResponse, ApiError> {
    let rows = state.auth().list_api_keys(principal.user().id).await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let summary = ApiKeySummary::from(row);
            resource("apiKey", summary.id, &summary)
        })
        .collect();
    let doc: Document<Value> = Document::new(Value::Array(items));
    Ok(doc.into_response_with(StatusCode::OK))
}

/// DELETE /api-key/{id}
pub(crate) async fn revoke(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let deleted = state.auth().revoke_api_key(principal.user().id, id).await?;
    let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({ "success": deleted }));
    Ok(doc.into_response_with(StatusCode::OK))
}
