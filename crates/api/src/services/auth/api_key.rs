//! `AuthService` api-key operations: mint / list / revoke. Every operation
//! requires an authenticated caller (resolved in the handler via `Principal`).

use db::auth::{ApiKeyRow, CreateApiKey};
use uuid::Uuid;

use crate::error::ApiError;
use crate::http::auth_inputs::CreateApiKeyRequest;
use crate::services::auth::{AuthService, tokens};

/// A freshly minted key + its plaintext (shown exactly once).
pub(crate) struct CreatedApiKey {
    pub(crate) row: ApiKeyRow,
    pub(crate) plaintext: String,
}

#[allow(clippy::multiple_inherent_impl)] // AuthService is intentionally split per-endpoint across files (mirrors the webhook fold).
impl AuthService {
    pub(crate) async fn create_api_key(
        &self,
        user_id: Uuid,
        body: &CreateApiKeyRequest,
    ) -> Result<CreatedApiKey, ApiError> {
        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let key_hash = tokens::hash_api_key(&plaintext);
        let start = Some(tokens::key_prefix_hint(&plaintext, 6));

        let permissions = body
            .permissions
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .filter(|s| !s.is_empty());

        let row = self
            .auth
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

        Ok(CreatedApiKey { row, plaintext })
    }

    pub(crate) async fn list_api_keys(&self, user_id: Uuid) -> Result<Vec<ApiKeyRow>, ApiError> {
        Ok(self.auth.api_keys().list_for_user(user_id).await?)
    }

    /// Hard-delete `id` if it belongs to `user_id`. Returns whether a row was
    /// deleted. A non-owned key returns `Forbidden` (403 prevents enumeration).
    pub(crate) async fn revoke_api_key(
        &self,
        user_id: Uuid,
        id: Uuid,
    ) -> Result<bool, ApiError> {
        let key = self
            .auth
            .api_keys()
            .get(id)
            .await?
            .ok_or(ApiError::AuthForbidden)?; // 404 vs 403: 403 prevents enumeration.
        if key.reference_id != user_id {
            return Err(ApiError::AuthForbidden);
        }

        let deleted = self.auth.api_keys().delete(id).await?;
        if deleted {
            self.auth.cache.invalidate_by_key_id(id).await;
        }
        Ok(deleted)
    }
}
