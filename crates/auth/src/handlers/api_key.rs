//! `/api/auth/api-key` endpoints. Requires an authenticated session (cookie
//! OR an existing api-key bearer) for every operation — there's no
//! "anonymous create" path.
//!
//! - `POST   /api-key`        → mint a fresh key, return plaintext **once**
//! - `GET    /api-key`        → list the caller's keys (no plaintext)
//! - `DELETE /api-key/{id}`   → revoke a key (also evicts the moka cache)

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use db::auth::CreateApiKey;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
use validation::{Document, resource};

use crate::error::{AuthError, AuthResult};
use crate::extract::JsonBody;
use crate::middleware::Principal;
use crate::state::AuthState;
use crate::tokens;

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateApiKeyRequest {
    /// Optional human label. Better Auth caps this at 32 chars by default.
    #[serde(default)]
    pub name: Option<String>,
    /// Optional absolute expiry. If omitted the key never expires.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    /// Optional JSON `KeyPermissions` blob, stored as a text column. The
    /// resource-authorization middleware (Phase 4) intersects this with the
    /// caller's role bounds; this endpoint accepts it verbatim.
    #[serde(default)]
    pub permissions: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApiKeySummary {
    pub id: Uuid,
    pub name: Option<String>,
    pub prefix: Option<String>,
    pub start: Option<String>,
    pub user_id: Uuid,
    pub enabled: Option<bool>,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_request: Option<DateTime<Utc>>,
    pub request_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Decoded JSON if `apikey.permissions` parsed successfully.
    pub permissions: Option<Value>,
}

impl From<db::auth::ApiKeyRow> for ApiKeySummary {
    fn from(row: db::auth::ApiKeyRow) -> Self {
        let permissions = row
            .permissions
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        Self {
            id: row.id,
            name: row.name,
            prefix: row.prefix,
            start: row.start,
            user_id: row.reference_id,
            enabled: row.enabled,
            expires_at: row.expires_at,
            last_request: row.last_request,
            request_count: row.request_count,
            created_at: row.created_at,
            updated_at: row.updated_at,
            permissions,
        }
    }
}

/// POST /api-key
pub(crate) async fn create(
    State(state): State<AuthState>,
    principal: Principal,
    JsonBody(body): JsonBody<CreateApiKeyRequest>,
) -> AuthResult<impl IntoResponse> {
    let user_id = principal.user().id;

    let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
    let key_hash = tokens::hash_api_key(&plaintext);
    let start = Some(tokens::key_prefix_hint(&plaintext, 6));

    let permissions = body
        .permissions
        .as_ref()
        .map(|v| serde_json::to_string(v).unwrap_or_default())
        .filter(|s| !s.is_empty());

    let row = state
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

    // Plaintext is returned exactly once, in `meta` — the row only stores the
    // hash, so this is the user's only chance to copy it.
    let doc: Document<Value> =
        Document::new(resource("apiKey", key_id, &summary)).with_meta(json!({ "key": plaintext }));
    Ok(doc.into_response_with(StatusCode::CREATED))
}

/// GET /api-key
pub(crate) async fn list(
    State(state): State<AuthState>,
    principal: Principal,
) -> AuthResult<impl IntoResponse> {
    let rows = state.api_keys().list_for_user(principal.user().id).await?;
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
    State(state): State<AuthState>,
    principal: Principal,
    Path(id): Path<Uuid>,
) -> AuthResult<impl IntoResponse> {
    let key = state
        .api_keys()
        .get(id)
        .await?
        .ok_or(AuthError::Forbidden)?; // 404 vs 403: 403 prevents enumeration.
    if key.reference_id != principal.user().id {
        return Err(AuthError::Forbidden);
    }

    let deleted = state.api_keys().delete(id).await?;
    if deleted {
        state.cache.invalidate_by_key_id(id).await;
    }
    let doc: Document<Value> = Document::new(Value::Null).with_meta(json!({ "success": deleted }));
    Ok(doc.into_response_with(StatusCode::OK))
}
