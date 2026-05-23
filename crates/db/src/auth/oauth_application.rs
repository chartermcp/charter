use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// OIDC client registration row. Created by RFC 7591 dynamic-registration as
/// well as manual admin entries.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct OauthApplicationRow {
    pub id: Uuid,
    pub name: String,
    pub icon: Option<String>,
    /// JSON-encoded RFC 7591 metadata (text per Better Auth schema).
    pub metadata: Option<String>,
    #[sqlx(rename = "clientId")]
    #[serde(rename = "clientId")]
    pub client_id: String,
    /// Hashed client_secret (e.g. argon2). NULL for public clients.
    #[sqlx(rename = "clientSecret")]
    #[serde(rename = "clientSecret")]
    pub client_secret: Option<String>,
    /// JSON array of redirect URIs, stored as text per Better Auth schema.
    #[sqlx(rename = "redirectUrls")]
    #[serde(rename = "redirectUrls")]
    pub redirect_urls: String,
    /// Client type: "web" | "native" | "user-agent-based" | "public".
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    pub r#type: String,
    pub disabled: Option<bool>,
    #[sqlx(rename = "userId")]
    #[serde(rename = "userId")]
    pub user_id: Option<Uuid>,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateOauthApplication {
    pub name: String,
    pub icon: Option<String>,
    pub metadata: Option<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_urls: String,
    pub r#type: String,
    pub user_id: Option<Uuid>,
}

const SELECT_COLS: &str = r#"id, name, icon, metadata, "clientId", "clientSecret", "redirectUrls", type, disabled, "userId", "createdAt", "updatedAt""#;

#[derive(Debug, Clone)]
pub struct OauthApplications {
    pool: PgPool,
}

impl OauthApplications {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn find_by_client_id(
        &self,
        client_id: &str,
    ) -> Result<Option<OauthApplicationRow>> {
        let row = sqlx::query_as::<_, OauthApplicationRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "oauthApplication" WHERE "clientId" = $1"#
        )))
        .bind(client_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn create(&self, input: CreateOauthApplication) -> Result<OauthApplicationRow> {
        let row = sqlx::query_as::<_, OauthApplicationRow>(AssertSqlSafe(format!(
            r#"INSERT INTO "oauthApplication"
                 (name, icon, metadata, "clientId", "clientSecret",
                  "redirectUrls", type, "userId")
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.name)
        .bind(&input.icon)
        .bind(&input.metadata)
        .bind(&input.client_id)
        .bind(&input.client_secret)
        .bind(&input.redirect_urls)
        .bind(&input.r#type)
        .bind(input.user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn disable(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(
            r#"UPDATE "oauthApplication" SET disabled = true, "updatedAt" = now() WHERE id = $1"#,
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(r#"DELETE FROM "oauthApplication" WHERE id = $1"#)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
