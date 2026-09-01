use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// Who a key belongs to. An enum rather than two `Option`s, so callers can't
/// end up handling an owner that is neither or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiKeyOwner {
    User(Uuid),
    ServiceAccount(Uuid),
}

impl ApiKeyOwner {
    /// The underlying row id, whichever arm this is.
    #[must_use]
    pub const fn id(&self) -> Uuid {
        match self {
            Self::User(id) | Self::ServiceAccount(id) => *id,
        }
    }
}

/// An API key.
///
/// `token_hash` is a plain SHA-256 of the key, not a password hash: the key is
/// randomly generated, so there is nothing to guess. `token_prefix` is its
/// first few characters, so a key is recognizable in a listing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyRow {
    pub id: Uuid,
    pub name: Option<String>,
    #[serde(rename = "tokenPrefix", alias = "token_prefix")]
    pub token_prefix: String,
    #[serde(rename = "tokenHash", alias = "token_hash")]
    pub token_hash: String,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Option<Uuid>,
    #[serde(rename = "serviceAccountId", alias = "service_account_id")]
    pub service_account_id: Option<Uuid>,
    pub enabled: bool,
    #[serde(rename = "expiresAt", alias = "expires_at")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastRequest", alias = "last_request")]
    pub last_request: Option<DateTime<Utc>>,
    #[serde(rename = "requestCount", alias = "request_count")]
    pub request_count: i64,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

impl ApiKeyRow {
    /// Who this key belongs to.
    ///
    /// `None` means the row has no owner, which the database shouldn't allow.
    /// Treat it as corrupt and refuse the key rather than guessing.
    #[must_use]
    pub const fn owner(&self) -> Option<ApiKeyOwner> {
        match (self.user_id, self.service_account_id) {
            (Some(id), None) => Some(ApiKeyOwner::User(id)),
            (None, Some(id)) => Some(ApiKeyOwner::ServiceAccount(id)),
            (Some(_), Some(_)) | (None, None) => None,
        }
    }
}

/// Insert input for [`ApiKeys::create`].
#[derive(Debug, Clone)]
pub struct CreateApiKey {
    pub owner: ApiKeyOwner,
    pub name: Option<String>,
    /// Leading characters of the plaintext, for display.
    pub token_prefix: String,
    /// SHA-256 base64url no padding of the full plaintext.
    pub token_hash: String,
    pub expires_at: Option<DateTime<Utc>>,
}

/// Query builder over the `api_keys` table.
#[derive(Clone)]
pub struct ApiKeys {
    db: Arc<dyn Database>,
}

impl ApiKeys {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<ApiKeyRow>> {
        let rows = self
            .db
            .query_as::<ApiKeyRow>(
                "SELECT to_jsonb(k) FROM metadata_api_keys k WHERE k.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Look up by hashed token, for bearer validation. Disabled keys never
    /// match, so a revoked key fails as if it had never existed.
    pub async fn find_by_hash(&self, token_hash: &str) -> Result<Option<ApiKeyRow>> {
        let rows = self
            .db
            .query_as::<ApiKeyRow>(
                "SELECT to_jsonb(k) FROM metadata_api_keys k WHERE k.token_hash = $1 AND k.enabled",
                &[json!(token_hash)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<ApiKeyRow>> {
        self.db
            .query_as::<ApiKeyRow>(
                "SELECT to_jsonb(k) FROM metadata_api_keys k \
                 WHERE k.user_id = $1::uuid ORDER BY k.created_at DESC",
                &[json!(user_id)],
            )
            .await
            .map_err(Into::into)
    }

    pub async fn list_for_service_account(&self, account_id: Uuid) -> Result<Vec<ApiKeyRow>> {
        self.db
            .query_as::<ApiKeyRow>(
                "SELECT to_jsonb(k) FROM metadata_api_keys k \
                 WHERE k.service_account_id = $1::uuid ORDER BY k.created_at DESC",
                &[json!(account_id)],
            )
            .await
            .map_err(Into::into)
    }

    pub async fn create(&self, input: CreateApiKey) -> Result<ApiKeyRow> {
        // Only one of the two columns is ever bound; the table's CHECK
        // constraint is what actually guarantees that, so a future caller
        // can't quietly set both.
        let (user_id, service_account_id) = match input.owner {
            ApiKeyOwner::User(id) => (Some(id), None),
            ApiKeyOwner::ServiceAccount(id) => (None, Some(id)),
        };

        let rows = self
            .db
            .query_as::<ApiKeyRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_api_keys
                         (name, token_prefix, token_hash, user_id, service_account_id, expires_at)
                     VALUES ($1, $2, $3, $4::uuid, $5::uuid, $6::timestamptz)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.token_prefix),
                    json!(input.token_hash),
                    json!(user_id),
                    json!(service_account_id),
                    json!(input.expires_at),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// Bump `last_request` and increment `request_count`. Cheap enough to run
    /// on every authenticated request.
    pub async fn touch(&self, id: Uuid) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_api_keys
                 SET last_request = now(), request_count = request_count + 1
                 WHERE id = $1::uuid
                 RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    pub async fn disable(&self, id: Uuid) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_api_keys SET enabled = false, updated_at = now() \
                 WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_api_keys WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_api_keys \
                 WHERE expires_at IS NOT NULL AND expires_at < now() \
                 RETURNING to_jsonb(id)",
                &[],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}
