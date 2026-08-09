//! `/api/auth/api-key` endpoints. Requires an authenticated principal (cookie
//! or an existing api-key bearer) for every operation.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::auth::{ApiKeyOwner, CreateApiKey};
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, Valid, resource};

use crate::handlers::auth::inputs::{ApiKeySummary, CreateApiKeyRequest};
use crate::handlers::auth::principal::Principal;
use crate::services::auth::error::AuthError;
use crate::services::auth::tokens;
use crate::state::AppState;

/// `POST /api-key`
pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Principal,
    Valid(body): Valid<CreateApiKeyRequest>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "create", "auth.api_key", async {
        let auth = state.auth();

        // This endpoint mints keys for the calling human only. Service-account
        // keys are provisioned out of band via `charter service-account`, so a
        // user can't hand themselves a machine identity over HTTP.
        let user_id = principal.user_id().ok_or(AuthError::Forbidden)?;

        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

        let row = auth
            .api_keys()
            .create(CreateApiKey {
                owner: ApiKeyOwner::User(user_id),
                name: body.name.clone(),
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: body.expires_at,
            })
            .await?;

        let summary = ApiKeySummary::from(row);
        let key_id = summary.id;

        // Plaintext returned exactly once, in `meta` — only the hash is stored.
        let doc: Document<Value> = Document::new(resource("apiKey", key_id, &summary))
            .with_meta(json!({ "key": plaintext }));
        Ok(doc.into_response_with(StatusCode::CREATED))
    })
    .await
}

/// `GET /api-key`
pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Principal,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "read", "auth.api_key", async {
        let user_id = principal.user_id().ok_or(AuthError::Forbidden)?;
        let rows = state.auth().api_keys().list_for_user(user_id).await?;
        let items: Vec<Value> = rows
            .into_iter()
            .map(|row| {
                let summary = ApiKeySummary::from(row);
                resource("apiKey", summary.id, &summary)
            })
            .collect();
        let doc: Document<Value> = Document::new(Value::Array(items));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}

/// `DELETE /api-key/{id}`. Hard-deletes `id` if owned by the caller; a
/// non-owned key returns `Forbidden` (403 prevents enumeration).
pub(crate) async fn revoke(
    State(state): State<AppState>,
    principal: Principal,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AuthError> {
    let telemetry = state.telemetry();
    crate::telemetry::with_resource_span(&telemetry, "delete", "auth.api_key", async {
        let auth = state.auth();
        let user_id = principal.user_id().ok_or(AuthError::Forbidden)?;

        // 403 rather than 404 for a key owned by someone else, so this can't be
        // used to probe which key ids exist.
        let key = auth.api_keys().get(id).await?.ok_or(AuthError::Forbidden)?;
        if key.user_id != Some(user_id) {
            return Err(AuthError::Forbidden);
        }

        let deleted = auth.api_keys().delete(id).await?;
        if deleted {
            auth.cache.invalidate_by_key_id(id).await;
        }

        let doc: Document<Value> =
            Document::new(Value::Null).with_meta(json!({ "success": deleted }));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}
