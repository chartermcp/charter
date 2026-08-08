use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// Per-grant access + refresh token row. Tokens are opaque random strings
/// (Better Auth's `mcp` plugin, not JWTs). `audience` is the Charter
/// `mcpAudience` plugin extension, populated after issuance from the
/// requested `resource` parameter; the MCP handler enforces strict equality
/// on every authenticated request.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OauthAccessTokenRow {
    pub id: Uuid,
    #[serde(rename = "accessToken", alias = "access_token")]
    pub access_token: String,
    #[serde(rename = "refreshToken", alias = "refresh_token")]
    pub refresh_token: String,
    #[serde(rename = "accessTokenExpiresAt", alias = "access_token_expires_at")]
    pub access_token_expires_at: DateTime<Utc>,
    #[serde(rename = "refreshTokenExpiresAt", alias = "refresh_token_expires_at")]
    pub refresh_token_expires_at: DateTime<Utc>,
    #[serde(rename = "clientId", alias = "client_id")]
    pub client_id: String,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Option<Uuid>,
    pub scopes: String,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
    /// Resource URI this token is bound to (RFC 8707). NULL means unbound.
    pub audience: Option<String>,
}

/// Insert input for [`OauthAccessTokens::create`].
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

/// Query builder over the `oauth_access_tokens` table.
#[derive(Clone)]
pub struct OauthAccessTokens {
    db: Arc<dyn Database>,
}

impl OauthAccessTokens {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn find_by_access_token(&self, token: &str) -> Result<Option<OauthAccessTokenRow>> {
        let rows = self
            .db
            .query_as::<OauthAccessTokenRow>(
                "SELECT to_jsonb(t) FROM oauth_access_tokens t WHERE t.access_token = $1",
                &[json!(token)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_refresh_token(&self, token: &str) -> Result<Option<OauthAccessTokenRow>> {
        let rows = self
            .db
            .query_as::<OauthAccessTokenRow>(
                "SELECT to_jsonb(t) FROM oauth_access_tokens t WHERE t.refresh_token = $1",
                &[json!(token)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateOauthAccessToken) -> Result<OauthAccessTokenRow> {
        let rows = self
            .db
            .query_as::<OauthAccessTokenRow>(
                "WITH inserted AS (
                     INSERT INTO oauth_access_tokens
                         (access_token, refresh_token,
                          access_token_expires_at, refresh_token_expires_at,
                          client_id, user_id, scopes, audience)
                     VALUES ($1, $2, $3::timestamptz, $4::timestamptz, $5, $6::uuid, $7, $8)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.access_token),
                    json!(input.refresh_token),
                    json!(input.access_token_expires_at),
                    json!(input.refresh_token_expires_at),
                    json!(input.client_id),
                    json!(input.user_id),
                    json!(input.scopes),
                    json!(input.audience),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn set_audience(&self, access_token: &str, audience: &str) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE oauth_access_tokens SET audience = $2, updated_at = now()
                 WHERE access_token = $1
                 RETURNING to_jsonb(id)",
                &[json!(access_token), json!(audience)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM oauth_access_tokens WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    pub async fn delete_by_access_token(&self, token: &str) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM oauth_access_tokens WHERE access_token = $1 \
                 RETURNING to_jsonb(id)",
                &[json!(token)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM oauth_access_tokens WHERE refresh_token_expires_at < now() \
                 RETURNING to_jsonb(id)",
                &[],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}
