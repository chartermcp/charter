use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// Bearer token row. `key` stores the SHA-256(base64url-no-pad) hash of the
/// plaintext token; `reference_id` is the owning user id.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyRow {
    pub id: Uuid,
    #[serde(rename = "configId", alias = "config_id")]
    pub config_id: String,
    pub name: Option<String>,
    pub start: Option<String>,
    #[serde(rename = "referenceId", alias = "reference_id")]
    pub reference_id: Uuid,
    pub prefix: Option<String>,
    pub key: String,
    #[serde(rename = "refillInterval", alias = "refill_interval")]
    pub refill_interval: Option<i64>,
    #[serde(rename = "refillAmount", alias = "refill_amount")]
    pub refill_amount: Option<i32>,
    #[serde(rename = "lastRefillAt", alias = "last_refill_at")]
    pub last_refill_at: Option<DateTime<Utc>>,
    pub enabled: Option<bool>,
    #[serde(rename = "rateLimitEnabled", alias = "rate_limit_enabled")]
    pub rate_limit_enabled: Option<bool>,
    #[serde(rename = "rateLimitTimeWindow", alias = "rate_limit_time_window")]
    pub rate_limit_time_window: Option<i64>,
    #[serde(rename = "rateLimitMax", alias = "rate_limit_max")]
    pub rate_limit_max: Option<i32>,
    #[serde(rename = "requestCount", alias = "request_count")]
    pub request_count: i64,
    pub remaining: Option<i32>,
    #[serde(rename = "lastRequest", alias = "last_request")]
    pub last_request: Option<DateTime<Utc>>,
    #[serde(rename = "expiresAt", alias = "expires_at")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
    /// JSON-encoded `KeyPermissions` blob (text per Better Auth schema).
    pub permissions: Option<String>,
    /// JSON-encoded user metadata (text per Better Auth schema).
    pub metadata: Option<String>,
}

/// Insert input for [`ApiKeys::create`].
#[derive(Debug, Clone, Default)]
pub struct CreateApiKey {
    pub user_id: Uuid,
    pub name: Option<String>,
    pub prefix: Option<String>,
    pub start: Option<String>,
    /// Hashed key (SHA-256 base64url no padding).
    pub key_hash: String,
    pub config_id: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub permissions: Option<String>,
    pub metadata: Option<String>,
    pub rate_limit_enabled: Option<bool>,
    pub rate_limit_max: Option<i32>,
    pub rate_limit_time_window: Option<i64>,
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
                "SELECT to_jsonb(k) FROM api_keys k WHERE k.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Look up by hashed key, for bearer-token validation.
    pub async fn find_by_hash(&self, key_hash: &str) -> Result<Option<ApiKeyRow>> {
        let rows = self
            .db
            .query_as::<ApiKeyRow>(
                "SELECT to_jsonb(k) FROM api_keys k \
                 WHERE k.key = $1 AND COALESCE(k.enabled, true)",
                &[json!(key_hash)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<ApiKeyRow>> {
        let rows = self
            .db
            .query_as::<ApiKeyRow>(
                "SELECT to_jsonb(k) FROM api_keys k \
                 WHERE k.reference_id = $1::uuid ORDER BY k.created_at DESC",
                &[json!(user_id)],
            )
            .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateApiKey) -> Result<ApiKeyRow> {
        let rows = self
            .db
            .query_as::<ApiKeyRow>(
                "WITH inserted AS (
                     INSERT INTO api_keys
                         (config_id, name, start, reference_id, prefix, key,
                          expires_at, permissions, metadata,
                          rate_limit_enabled, rate_limit_max, rate_limit_time_window)
                     VALUES (COALESCE($1, 'default'), $2, $3, $4::uuid, $5, $6,
                             $7::timestamptz, $8, $9, $10::boolean, $11::int, $12::bigint)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.config_id),
                    json!(input.name),
                    json!(input.start),
                    json!(input.user_id),
                    json!(input.prefix),
                    json!(input.key_hash),
                    json!(input.expires_at),
                    json!(input.permissions),
                    json!(input.metadata),
                    json!(input.rate_limit_enabled),
                    json!(input.rate_limit_max),
                    json!(input.rate_limit_time_window),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// Bump `last_request` and increment `request_count`. Cheap enough to run
    /// on every authenticated request.
    pub async fn touch(&self, id: Uuid) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE api_keys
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
                "UPDATE api_keys SET enabled = false, updated_at = now() \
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
                "DELETE FROM api_keys WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM api_keys \
                 WHERE expires_at IS NOT NULL AND expires_at < now() \
                 RETURNING to_jsonb(id)",
                &[],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}
