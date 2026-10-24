//! `/api/auth/api-key` endpoints. Requires an authenticated principal (cookie
//! or an existing api-key bearer) for every operation.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kernel::db::auth::{ApiKeyRow, CreateApiKey};
use kernel::validation::{Document, resource};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::handlers::auth::inputs::{ApiKeySummary, CreateApiKeyRequest};
use crate::handlers::auth::principal::Principal;
use crate::http::{JsonApiRespond, Valid};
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
    crate::telemetry::with_resource_span(&telemetry, "create", "auth.api_key", async move {
        let auth = state.auth();

        let user_id = principal.user_id();

        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);

        let row = auth
            .api_keys()
            .create(CreateApiKey {
                user_id,
                name: body.name,
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: body.expires_at,
            })
            .await?;
        record_key(&state, &principal, "api_key.created", &row).await;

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
            .list_for_user(principal.user_id())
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
        let user_id = principal.user_id();

        // 403 rather than 404 for a key owned by someone else, so this can't be
        // used to probe which key ids exist.
        let key = auth.api_keys().get(id).await?.ok_or(AuthError::Forbidden)?;
        if key.user_id != user_id {
            return Err(AuthError::Forbidden);
        }

        let deleted = auth.api_keys().delete(id).await?;
        if deleted {
            auth.cache.invalidate_by_key_id(id).await;
            record_key(&state, &principal, "api_key.deleted", &key).await;
        }

        let doc: Document<Value> =
            Document::new(Value::Null).with_meta(json!({ "success": deleted }));
        Ok(doc.into_response_with(StatusCode::OK))
    })
    .await
}

/// Id, name, and prefix only. The hash and the plaintext stay off the ledger.
async fn record_key(state: &AppState, principal: &Principal, action: &str, row: &ApiKeyRow) {
    let side = if action.ends_with("deleted") {
        "before"
    } else {
        "after"
    };
    let body = json!({
        "id": row.id,
        "name": row.name,
        "tokenPrefix": row.token_prefix,
        "userId": row.user_id,
    });
    let mut data = serde_json::Map::new();
    data.insert(side.to_owned(), body);
    kernel::ledger::Activity::new(
        state.ledger(),
        kernel::ledger::Entity {
            kind: "user".to_owned(),
            id: principal.user_id().to_string(),
            label: Some(principal.user().name.clone()),
        },
        "http",
    )
    .record(
        action,
        kernel::ledger::Entity {
            kind: "api_key".to_owned(),
            id: row.id.to_string(),
            label: row.name.clone(),
        },
        Value::Object(data),
    )
    .await;
}
