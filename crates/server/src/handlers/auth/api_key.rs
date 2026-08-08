//! `/api/auth/api-key` endpoints. Requires an authenticated principal (cookie
//! or an existing api-key bearer) for every operation.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use db::auth::CreateApiKey;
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
        let user_id = principal.user().id;

        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let key_hash = tokens::hash_api_key(&plaintext);
        let start = Some(tokens::key_prefix_hint(&plaintext, 6));

        let permissions = body
            .permissions
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .filter(|s| !s.is_empty());

        let row = auth
            .api_keys()
            .create(CreateApiKey {
                user_id,
                name: body.name.clone(),
                prefix: Some(tokens::DEFAULT_API_KEY_PREFIX.to_owned()),
                start,
                key_hash,
                config_id: None,
                expires_at: body.expires_at,
                permissions,
                metadata: None,
                rate_limit_enabled: None,
                rate_limit_max: None,
                rate_limit_time_window: None,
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
        let rows = state
            .auth()
            .api_keys()
            .list_for_user(principal.user().id)
            .await?;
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
        let user_id = principal.user().id;

        let key = auth.api_keys().get(id).await?.ok_or(AuthError::Forbidden)?;
        if key.reference_id != user_id {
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
