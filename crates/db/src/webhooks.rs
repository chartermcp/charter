use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct WebhookRow {
    pub id: Uuid,
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: bool,
    pub headers: Option<Value>,
    pub retry_config: Option<Value>,
    pub field_ids: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct CreateWebhook {
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: Option<bool>,
    pub headers: Option<Value>,
    pub retry_config: Option<Value>,
    pub field_ids: Option<Value>,
}

#[allow(clippy::option_option)] // outer Some = "update this column"; inner Option = SQL NULL
#[derive(Debug, Clone, Default)]
pub struct UpdateWebhook {
    pub url: Option<String>,
    pub event_pattern: Option<String>,
    pub enabled: Option<bool>,
    pub headers: Option<Option<Value>>,
    pub retry_config: Option<Option<Value>>,
    pub field_ids: Option<Option<Value>>,
}

const COLUMNS: &str = "id, name, url, event_pattern, enabled, headers, retry_config, \
     field_ids, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct Webhooks {
    pool: PgPool,
}

impl Webhooks {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn list(&self) -> Result<Vec<WebhookRow>> {
        let sql = format!("SELECT {COLUMNS} FROM sn_webhooks ORDER BY name");
        let rows = sqlx::query_as::<_, WebhookRow>(AssertSqlSafe(sql))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<WebhookRow>> {
        let sql = format!("SELECT {COLUMNS} FROM sn_webhooks WHERE id = $1");
        let row = sqlx::query_as::<_, WebhookRow>(AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn create(&self, input: CreateWebhook) -> Result<WebhookRow> {
        let sql = format!(
            "INSERT INTO sn_webhooks
                (name, url, event_pattern, enabled, headers, retry_config, field_ids)
             VALUES ($1, $2, $3, COALESCE($4, true), $5, $6, $7)
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, WebhookRow>(AssertSqlSafe(sql))
            .bind(&input.name)
            .bind(&input.url)
            .bind(&input.event_pattern)
            .bind(input.enabled)
            .bind(&input.headers)
            .bind(&input.retry_config)
            .bind(&input.field_ids)
            .fetch_one(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn update(&self, id: Uuid, input: UpdateWebhook) -> Result<Option<WebhookRow>> {
        let headers_set = input.headers.is_some();
        let headers_value = input.headers.unwrap_or(None);
        let retry_set = input.retry_config.is_some();
        let retry_value = input.retry_config.unwrap_or(None);
        let field_ids_set = input.field_ids.is_some();
        let field_ids_value = input.field_ids.unwrap_or(None);

        let sql = format!(
            "UPDATE sn_webhooks SET
                url           = COALESCE($2, url),
                event_pattern = COALESCE($3, event_pattern),
                enabled       = COALESCE($4, enabled),
                headers       = CASE WHEN $5 THEN $6 ELSE headers END,
                retry_config  = CASE WHEN $7 THEN $8 ELSE retry_config END,
                field_ids     = CASE WHEN $9 THEN $10 ELSE field_ids END,
                updated_at    = now()
             WHERE id = $1
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query_as::<_, WebhookRow>(AssertSqlSafe(sql))
            .bind(id)
            .bind(&input.url)
            .bind(&input.event_pattern)
            .bind(input.enabled)
            .bind(headers_set)
            .bind(&headers_value)
            .bind(retry_set)
            .bind(&retry_value)
            .bind(field_ids_set)
            .bind(&field_ids_value)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM sn_webhooks WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
