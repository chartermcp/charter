use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// One credential row per (provider, externalAccountId). Better Auth uses
/// `providerId = "credential"` for password rows; OAuth providers use their
/// provider id (e.g. `"google"`, `"github"`).
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct AccountRow {
    pub id: Uuid,
    #[sqlx(rename = "accountId")]
    #[serde(rename = "accountId")]
    pub account_id: String,
    #[sqlx(rename = "providerId")]
    #[serde(rename = "providerId")]
    pub provider_id: String,
    #[sqlx(rename = "userId")]
    #[serde(rename = "userId")]
    pub user_id: Uuid,
    #[sqlx(rename = "accessToken")]
    #[serde(rename = "accessToken")]
    pub access_token: Option<String>,
    #[sqlx(rename = "refreshToken")]
    #[serde(rename = "refreshToken")]
    pub refresh_token: Option<String>,
    #[sqlx(rename = "idToken")]
    #[serde(rename = "idToken")]
    pub id_token: Option<String>,
    #[sqlx(rename = "accessTokenExpiresAt")]
    #[serde(rename = "accessTokenExpiresAt")]
    pub access_token_expires_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "refreshTokenExpiresAt")]
    #[serde(rename = "refreshTokenExpiresAt")]
    pub refresh_token_expires_at: Option<DateTime<Utc>>,
    pub scope: Option<String>,
    pub password: Option<String>,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateAccount {
    pub user_id: Uuid,
    pub account_id: String,
    pub provider_id: String,
    pub password: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub access_token_expires_at: Option<DateTime<Utc>>,
    pub refresh_token_expires_at: Option<DateTime<Utc>>,
    pub scope: Option<String>,
}

const SELECT_COLS: &str = r#"id, "accountId", "providerId", "userId", "accessToken", "refreshToken", "idToken", "accessTokenExpiresAt", "refreshTokenExpiresAt", scope, password, "createdAt", "updatedAt""#;

#[derive(Debug, Clone)]
pub struct Accounts {
    pool: PgPool,
}

impl Accounts {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Find a single (provider, accountId) row. `accountId` is the user's
    /// identifier within the provider — the user's id for "credential", the
    /// provider's user id (e.g. Google's `sub`) for social logins.
    pub async fn find_by_provider(
        &self,
        provider_id: &str,
        account_id: &str,
    ) -> Result<Option<AccountRow>> {
        let row = sqlx::query_as::<_, AccountRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM account
               WHERE "providerId" = $1 AND "accountId" = $2"#
        )))
        .bind(provider_id)
        .bind(account_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// All credentials a user has linked.
    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<AccountRow>> {
        let rows = sqlx::query_as::<_, AccountRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM account WHERE "userId" = $1 ORDER BY "createdAt""#
        )))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Find the user's password row (the `"credential"` provider).
    pub async fn find_credential(&self, user_id: Uuid) -> Result<Option<AccountRow>> {
        let row = sqlx::query_as::<_, AccountRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM account
               WHERE "userId" = $1 AND "providerId" = 'credential'"#
        )))
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn create(&self, input: CreateAccount) -> Result<AccountRow> {
        let row = sqlx::query_as::<_, AccountRow>(AssertSqlSafe(format!(
            r#"INSERT INTO account
                 ("accountId", "providerId", "userId", password,
                  "accessToken", "refreshToken", "idToken",
                  "accessTokenExpiresAt", "refreshTokenExpiresAt", scope)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.account_id)
        .bind(&input.provider_id)
        .bind(input.user_id)
        .bind(&input.password)
        .bind(&input.access_token)
        .bind(&input.refresh_token)
        .bind(&input.id_token)
        .bind(input.access_token_expires_at)
        .bind(input.refresh_token_expires_at)
        .bind(&input.scope)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// Replace the password hash on a "credential" account, bumping
    /// `updatedAt`. Returns `Ok(false)` if no matching row exists.
    pub async fn update_password(&self, user_id: Uuid, new_hash: &str) -> Result<bool> {
        let result = sqlx::query(
            r#"UPDATE account SET password = $2, "updatedAt" = now()
               WHERE "userId" = $1 AND "providerId" = 'credential'"#,
        )
        .bind(user_id)
        .bind(new_hash)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Replace cached OAuth tokens (typically after a refresh).
    #[allow(clippy::too_many_arguments)] // OAuth token bundle; struct wrapper adds no clarity at the single call site
    pub async fn update_tokens(
        &self,
        id: Uuid,
        access_token: Option<&str>,
        refresh_token: Option<&str>,
        id_token: Option<&str>,
        access_token_expires_at: Option<DateTime<Utc>>,
        refresh_token_expires_at: Option<DateTime<Utc>>,
    ) -> Result<bool> {
        let result = sqlx::query(
            r#"UPDATE account SET
                 "accessToken"           = $2,
                 "refreshToken"          = $3,
                 "idToken"               = $4,
                 "accessTokenExpiresAt"  = $5,
                 "refreshTokenExpiresAt" = $6,
                 "updatedAt"             = now()
               WHERE id = $1"#,
        )
        .bind(id)
        .bind(access_token)
        .bind(refresh_token)
        .bind(id_token)
        .bind(access_token_expires_at)
        .bind(refresh_token_expires_at)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query("DELETE FROM account WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
