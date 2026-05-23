use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Single-use token store. Better Auth uses this for email verification and
/// password reset; `identifier` is typically the user's email or user id, and
/// `value` is the hashed token.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct VerificationRow {
    pub id: Uuid,
    pub identifier: String,
    pub value: String,
    #[sqlx(rename = "expiresAt")]
    #[serde(rename = "expiresAt")]
    pub expires_at: DateTime<Utc>,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateVerification {
    pub identifier: String,
    pub value: String,
    pub expires_at: DateTime<Utc>,
}

const SELECT_COLS: &str = r#"id, identifier, value, "expiresAt", "createdAt", "updatedAt""#;

#[derive(Debug, Clone)]
pub struct Verifications {
    pool: PgPool,
}

impl Verifications {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, input: CreateVerification) -> Result<VerificationRow> {
        let row = sqlx::query_as::<_, VerificationRow>(AssertSqlSafe(format!(
            r#"INSERT INTO verification (identifier, value, "expiresAt")
               VALUES ($1, $2, $3) RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.identifier)
        .bind(&input.value)
        .bind(input.expires_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// Look up by hashed token value; verification tokens are not reusable by
    /// identifier alone — the caller must already know the token.
    pub async fn find_by_value(&self, value: &str) -> Result<Option<VerificationRow>> {
        let row = sqlx::query_as::<_, VerificationRow>(AssertSqlSafe(format!(
            r"SELECT {SELECT_COLS} FROM verification WHERE value = $1"
        )))
        .bind(value)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Atomically consume a verification token: returns the row if the value
    /// matches and is unexpired, while deleting it in the same statement.
    pub async fn consume(&self, value: &str) -> Result<Option<VerificationRow>> {
        let row = sqlx::query_as::<_, VerificationRow>(AssertSqlSafe(format!(
            r#"DELETE FROM verification
               WHERE value = $1 AND "expiresAt" > now()
               RETURNING {SELECT_COLS}"#
        )))
        .bind(value)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM verification WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let result = sqlx::query(r#"DELETE FROM verification WHERE "expiresAt" < now()"#)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }
}
