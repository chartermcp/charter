use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Records that a user has granted (or refused) a set of scopes to a client.
/// `consentGiven` distinguishes a positive consent from a "deny remember" row.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct OauthConsentRow {
    pub id: Uuid,
    #[sqlx(rename = "clientId")]
    #[serde(rename = "clientId")]
    pub client_id: String,
    #[sqlx(rename = "userId")]
    #[serde(rename = "userId")]
    pub user_id: Uuid,
    pub scopes: String,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[sqlx(rename = "consentGiven")]
    #[serde(rename = "consentGiven")]
    pub consent_given: bool,
}

#[derive(Debug, Clone)]
pub struct CreateOauthConsent {
    pub client_id: String,
    pub user_id: Uuid,
    pub scopes: String,
    pub consent_given: bool,
}

const SELECT_COLS: &str =
    r#"id, "clientId", "userId", scopes, "createdAt", "updatedAt", "consentGiven""#;

#[derive(Debug, Clone)]
pub struct OauthConsents {
    pool: PgPool,
}

impl OauthConsents {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Most recent consent for this (user, client) pair, if any.
    pub async fn find_latest(
        &self,
        user_id: Uuid,
        client_id: &str,
    ) -> Result<Option<OauthConsentRow>> {
        let row = sqlx::query_as::<_, OauthConsentRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "oauthConsent"
               WHERE "userId" = $1 AND "clientId" = $2
               ORDER BY "createdAt" DESC LIMIT 1"#
        )))
        .bind(user_id)
        .bind(client_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn record(&self, input: CreateOauthConsent) -> Result<OauthConsentRow> {
        let row = sqlx::query_as::<_, OauthConsentRow>(AssertSqlSafe(format!(
            r#"INSERT INTO "oauthConsent"
                 ("clientId", "userId", scopes, "consentGiven")
               VALUES ($1, $2, $3, $4)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.client_id)
        .bind(input.user_id)
        .bind(&input.scopes)
        .bind(input.consent_given)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn revoke(&self, user_id: Uuid, client_id: &str) -> Result<u64> {
        let result =
            sqlx::query(r#"DELETE FROM "oauthConsent" WHERE "userId" = $1 AND "clientId" = $2"#)
                .bind(user_id)
                .bind(client_id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected())
    }
}
