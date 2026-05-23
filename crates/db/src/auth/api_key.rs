use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Bearer token row. `key` stores the SHA-256(base64url-no-pad) hash of the
/// plaintext token; `referenceId` is the owning user id.
///
/// Better Auth's api-key plugin populates a large rate-limit/refill block;
/// nearly every column is nullable so unused features cost nothing.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ApiKeyRow {
    pub id: Uuid,
    #[sqlx(rename = "configId")]
    #[serde(rename = "configId")]
    pub config_id: String,
    pub name: Option<String>,
    pub start: Option<String>,
    #[sqlx(rename = "referenceId")]
    #[serde(rename = "referenceId")]
    pub reference_id: Uuid,
    pub prefix: Option<String>,
    pub key: String,
    #[sqlx(rename = "refillInterval")]
    #[serde(rename = "refillInterval")]
    pub refill_interval: Option<i64>,
    #[sqlx(rename = "refillAmount")]
    #[serde(rename = "refillAmount")]
    pub refill_amount: Option<i32>,
    #[sqlx(rename = "lastRefillAt")]
    #[serde(rename = "lastRefillAt")]
    pub last_refill_at: Option<DateTime<Utc>>,
    pub enabled: Option<bool>,
    #[sqlx(rename = "rateLimitEnabled")]
    #[serde(rename = "rateLimitEnabled")]
    pub rate_limit_enabled: Option<bool>,
    #[sqlx(rename = "rateLimitTimeWindow")]
    #[serde(rename = "rateLimitTimeWindow")]
    pub rate_limit_time_window: Option<i64>,
    #[sqlx(rename = "rateLimitMax")]
    #[serde(rename = "rateLimitMax")]
    pub rate_limit_max: Option<i32>,
    #[sqlx(rename = "requestCount")]
    #[serde(rename = "requestCount")]
    pub request_count: i64,
    pub remaining: Option<i32>,
    #[sqlx(rename = "lastRequest")]
    #[serde(rename = "lastRequest")]
    pub last_request: Option<DateTime<Utc>>,
    #[sqlx(rename = "expiresAt")]
    #[serde(rename = "expiresAt")]
    pub expires_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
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

const SELECT_COLS: &str = r#"id, "configId", name, start, "referenceId", prefix, key, "refillInterval", "refillAmount", "lastRefillAt", enabled, "rateLimitEnabled", "rateLimitTimeWindow", "rateLimitMax", "requestCount", remaining, "lastRequest", "expiresAt", "createdAt", "updatedAt", permissions, metadata"#;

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
            r"SELECT {SELECT_COLS} FROM apikey WHERE id = $1"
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
            r"SELECT {SELECT_COLS} FROM apikey WHERE key = $1 AND COALESCE(enabled, true)"
        )))
        .bind(key_hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<ApiKeyRow>> {
        let rows = sqlx::query_as::<_, ApiKeyRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM apikey WHERE "referenceId" = $1 ORDER BY "createdAt" DESC"#
        )))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateApiKey) -> Result<ApiKeyRow> {
        let row = sqlx::query_as::<_, ApiKeyRow>(AssertSqlSafe(format!(
            r#"INSERT INTO apikey
                 ("configId", name, start, "referenceId", prefix, key,
                  "expiresAt", permissions, metadata,
                  "rateLimitEnabled", "rateLimitMax", "rateLimitTimeWindow")
               VALUES (COALESCE($1, 'default'), $2, $3, $4, $5, $6,
                       $7, $8, $9, $10, $11, $12)
               RETURNING {SELECT_COLS}"#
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

    /// Bump `lastRequest` and increment `requestCount`. Cheap enough to run on
    /// every authenticated request; the touch is best-effort (errors propagate
    /// to the caller, but most callers will swallow them).
    pub async fn touch(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(
            r#"UPDATE apikey
               SET "lastRequest" = now(), "requestCount" = "requestCount" + 1
               WHERE id = $1"#,
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn disable(&self, id: Uuid) -> Result<bool> {
        let result =
            sqlx::query(r#"UPDATE apikey SET enabled = false, "updatedAt" = now() WHERE id = $1"#)
                .bind(id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM apikey WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let result = sqlx::query(
            r#"DELETE FROM apikey WHERE "expiresAt" IS NOT NULL AND "expiresAt" < now()"#,
        )
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}
