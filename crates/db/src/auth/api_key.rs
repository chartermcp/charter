use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Bearer token row. `key` stores the SHA-256(base64url-no-pad) hash of the
/// plaintext token; `reference_id` is the owning user id.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ApiKeyRow {
    pub id: Uuid,
    #[serde(rename = "configId")]
    pub config_id: String,
    pub name: Option<String>,
    pub start: Option<String>,
    #[serde(rename = "referenceId")]
    pub reference_id: Uuid,
    pub prefix: Option<String>,
    pub key: String,
    #[serde(rename = "refillInterval")]
    pub refill_interval: Option<i64>,
    #[serde(rename = "refillAmount")]
    pub refill_amount: Option<i32>,
    #[serde(rename = "lastRefillAt")]
    pub last_refill_at: Option<DateTime<Utc>>,
    pub enabled: Option<bool>,
    #[serde(rename = "rateLimitEnabled")]
    pub rate_limit_enabled: Option<bool>,
    #[serde(rename = "rateLimitTimeWindow")]
    pub rate_limit_time_window: Option<i64>,
    #[serde(rename = "rateLimitMax")]
    pub rate_limit_max: Option<i32>,
    #[serde(rename = "requestCount")]
    pub request_count: i64,
    pub remaining: Option<i32>,
    #[serde(rename = "lastRequest")]
    pub last_request: Option<DateTime<Utc>>,
    #[serde(rename = "expiresAt")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    /// JSON-encoded `KeyPermissions` blob (text per Better Auth schema).
    pub permissions: Option<String>,
    /// JSON-encoded user metadata (text per Better Auth schema).
    pub metadata: Option<String>,
}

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

const SELECT_COLS: &str = "id, config_id, name, start, reference_id, prefix, key, \
     refill_interval, refill_amount, last_refill_at, enabled, \
     rate_limit_enabled, rate_limit_time_window, rate_limit_max, \
     request_count, remaining, last_request, expires_at, created_at, updated_at, \
     permissions, metadata";

#[derive(Debug, Clone)]
pub struct ApiKeys {
    pool: PgPool,
}

impl ApiKeys {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<ApiKeyRow>> {
        let row = sqlx::query_as::<_, ApiKeyRow>(AssertSqlSafe(format!(
            "SELECT {SELECT_COLS} FROM api_keys WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Look up by hashed key. Use this for bearer-token validation: hash the
    /// plaintext token from the request, then call this.
    pub async fn find_by_hash(&self, key_hash: &str) -> Result<Option<ApiKeyRow>> {
        let row = sqlx::query_as::<_, ApiKeyRow>(AssertSqlSafe(format!(
            "SELECT {SELECT_COLS} FROM api_keys WHERE key = $1 AND COALESCE(enabled, true)"
        )))
        .bind(key_hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<ApiKeyRow>> {
        let rows = sqlx::query_as::<_, ApiKeyRow>(AssertSqlSafe(format!(
            "SELECT {SELECT_COLS} FROM api_keys WHERE reference_id = $1 ORDER BY created_at DESC"
        )))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateApiKey) -> Result<ApiKeyRow> {
        let row = sqlx::query_as::<_, ApiKeyRow>(AssertSqlSafe(format!(
            "INSERT INTO api_keys
                 (config_id, name, start, reference_id, prefix, key,
                  expires_at, permissions, metadata,
                  rate_limit_enabled, rate_limit_max, rate_limit_time_window)
             VALUES (COALESCE($1, 'default'), $2, $3, $4, $5, $6,
                     $7, $8, $9, $10, $11, $12)
             RETURNING {SELECT_COLS}"
        )))
        .bind(input.config_id)
        .bind(&input.name)
        .bind(&input.start)
        .bind(input.user_id)
        .bind(&input.prefix)
        .bind(&input.key_hash)
        .bind(input.expires_at)
        .bind(&input.permissions)
        .bind(&input.metadata)
        .bind(input.rate_limit_enabled)
        .bind(input.rate_limit_max)
        .bind(input.rate_limit_time_window)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// Bump `last_request` and increment `request_count`. Cheap enough to run
    /// on every authenticated request; errors propagate to the caller, but
    /// most callers will swallow them.
    pub async fn touch(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE api_keys
             SET last_request = now(), request_count = request_count + 1
             WHERE id = $1",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn disable(&self, id: Uuid) -> Result<bool> {
        let result =
            sqlx::query("UPDATE api_keys SET enabled = false, updated_at = now() WHERE id = $1")
                .bind(id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM api_keys WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let result =
            sqlx::query("DELETE FROM api_keys WHERE expires_at IS NOT NULL AND expires_at < now()")
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected())
    }
}
