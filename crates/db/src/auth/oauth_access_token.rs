use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Per-grant access + refresh token row.
///
/// Tokens are opaque random strings (Better Auth's `mcp` plugin issues 32-char
/// random tokens, not JWTs). `audience` is the Snaapi `mcpAudience` plugin
/// extension; it is populated after issuance with the requested `resource`
/// parameter (or a default), and the MCP handler enforces strict equality on
/// every authenticated request.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct OauthAccessTokenRow {
    pub id: Uuid,
    #[sqlx(rename = "accessToken")]
    #[serde(rename = "accessToken")]
    pub access_token: String,
    #[sqlx(rename = "refreshToken")]
    #[serde(rename = "refreshToken")]
    pub refresh_token: String,
    #[sqlx(rename = "accessTokenExpiresAt")]
    #[serde(rename = "accessTokenExpiresAt")]
    pub access_token_expires_at: DateTime<Utc>,
    #[sqlx(rename = "refreshTokenExpiresAt")]
    #[serde(rename = "refreshTokenExpiresAt")]
    pub refresh_token_expires_at: DateTime<Utc>,
    #[sqlx(rename = "clientId")]
    #[serde(rename = "clientId")]
    pub client_id: String,
    #[sqlx(rename = "userId")]
    #[serde(rename = "userId")]
    pub user_id: Option<Uuid>,
    pub scopes: String,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    /// Resource URI this token is bound to (RFC 8707). NULL means unbound.
    pub audience: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateOauthAccessToken {
    pub access_token: String,
    pub refresh_token: String,
    pub access_token_expires_at: DateTime<Utc>,
    pub refresh_token_expires_at: DateTime<Utc>,
    pub client_id: String,
    pub user_id: Option<Uuid>,
    pub scopes: String,
    pub audience: Option<String>,
}

const SELECT_COLS: &str = r#"id, "accessToken", "refreshToken", "accessTokenExpiresAt", "refreshTokenExpiresAt", "clientId", "userId", scopes, "createdAt", "updatedAt", audience"#;

#[derive(Debug, Clone)]
pub struct OauthAccessTokens {
    pool: PgPool,
}

impl OauthAccessTokens {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn find_by_access_token(&self, token: &str) -> Result<Option<OauthAccessTokenRow>> {
        let row = sqlx::query_as::<_, OauthAccessTokenRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "oauthAccessToken" WHERE "accessToken" = $1"#
        )))
        .bind(token)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn find_by_refresh_token(&self, token: &str) -> Result<Option<OauthAccessTokenRow>> {
        let row = sqlx::query_as::<_, OauthAccessTokenRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "oauthAccessToken" WHERE "refreshToken" = $1"#
        )))
        .bind(token)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn create(&self, input: CreateOauthAccessToken) -> Result<OauthAccessTokenRow> {
        let row = sqlx::query_as::<_, OauthAccessTokenRow>(AssertSqlSafe(format!(
            r#"INSERT INTO "oauthAccessToken"
                 ("accessToken", "refreshToken",
                  "accessTokenExpiresAt", "refreshTokenExpiresAt",
                  "clientId", "userId", scopes, audience)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.access_token)
        .bind(&input.refresh_token)
        .bind(input.access_token_expires_at)
        .bind(input.refresh_token_expires_at)
        .bind(&input.client_id)
        .bind(input.user_id)
        .bind(&input.scopes)
        .bind(&input.audience)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// US-006: bind the issued token to an audience after issuance. The MCP
    /// plugin doesn't write the audience itself, so the after-hook on
    /// `/mcp/token` calls this. Matches by `accessToken` (the plaintext value)
    /// to mirror the Deno hook's behavior exactly.
    pub async fn set_audience(&self, access_token: &str, audience: &str) -> Result<bool> {
        let result = sqlx::query(
            r#"UPDATE "oauthAccessToken" SET audience = $2, "updatedAt" = now()
               WHERE "accessToken" = $1"#,
        )
        .bind(access_token)
        .bind(audience)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(r#"DELETE FROM "oauthAccessToken" WHERE id = $1"#)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete_by_access_token(&self, token: &str) -> Result<bool> {
        let result = sqlx::query(r#"DELETE FROM "oauthAccessToken" WHERE "accessToken" = $1"#)
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let result = sqlx::query(
            r#"DELETE FROM "oauthAccessToken"
               WHERE "refreshTokenExpiresAt" < now()"#,
        )
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}
