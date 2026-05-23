use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct SessionRow {
    pub id: Uuid,
    #[sqlx(rename = "expiresAt")]
    #[serde(rename = "expiresAt")]
    pub expires_at: DateTime<Utc>,
    pub token: String,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[sqlx(rename = "ipAddress")]
    #[serde(rename = "ipAddress")]
    pub ip_address: Option<String>,
    #[sqlx(rename = "userAgent")]
    #[serde(rename = "userAgent")]
    pub user_agent: Option<String>,
    #[sqlx(rename = "userId")]
    #[serde(rename = "userId")]
    pub user_id: Uuid,
    #[sqlx(rename = "impersonatedBy")]
    #[serde(rename = "impersonatedBy")]
    pub impersonated_by: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateSession {
    pub user_id: Uuid,
    pub token: String,
    pub expires_at: DateTime<Utc>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
}

const SELECT_COLS: &str = r#"id, "expiresAt", token, "createdAt", "updatedAt", "ipAddress", "userAgent", "userId", "impersonatedBy""#;

#[derive(Debug, Clone)]
pub struct Sessions {
    pool: PgPool,
}

impl Sessions {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<SessionRow>> {
        let row = sqlx::query_as::<_, SessionRow>(AssertSqlSafe(format!(
            r"SELECT {SELECT_COLS} FROM session WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn find_by_token(&self, token: &str) -> Result<Option<SessionRow>> {
        let row = sqlx::query_as::<_, SessionRow>(AssertSqlSafe(format!(
            r"SELECT {SELECT_COLS} FROM session WHERE token = $1"
        )))
        .bind(token)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<SessionRow>> {
        let rows = sqlx::query_as::<_, SessionRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM session WHERE "userId" = $1 ORDER BY "createdAt" DESC"#
        )))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateSession) -> Result<SessionRow> {
        let row = sqlx::query_as::<_, SessionRow>(AssertSqlSafe(format!(
            r#"INSERT INTO session (token, "expiresAt", "userId", "ipAddress", "userAgent")
               VALUES ($1, $2, $3, $4, $5)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.token)
        .bind(input.expires_at)
        .bind(input.user_id)
        .bind(&input.ip_address)
        .bind(&input.user_agent)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn extend(&self, id: Uuid, expires_at: DateTime<Utc>) -> Result<Option<SessionRow>> {
        let row = sqlx::query_as::<_, SessionRow>(AssertSqlSafe(format!(
            r#"UPDATE session SET "expiresAt" = $2, "updatedAt" = now()
               WHERE id = $1 RETURNING {SELECT_COLS}"#
        )))
        .bind(id)
        .bind(expires_at)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM session WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete_by_token(&self, token: &str) -> Result<bool> {
        let result = sqlx::query("DELETE FROM session WHERE token = $1")
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Remove every session whose `expiresAt` is in the past. Returns the count
    /// of rows deleted. Cheap maintenance op safe to run on a timer.
    pub async fn purge_expired(&self) -> Result<u64> {
        let result = sqlx::query(r#"DELETE FROM session WHERE "expiresAt" < now()"#)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }
}
