use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

/// Records that a user has granted (or refused) a set of scopes to a client.
/// `consent_given` distinguishes a positive consent from a "deny remember" row.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct OauthConsentRow {
    pub id: Uuid,
    #[serde(rename = "clientId")]
    pub client_id: String,
    #[serde(rename = "userId")]
    pub user_id: Uuid,
    pub scopes: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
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

const SELECT_COLS: &str = "id, client_id, user_id, scopes, created_at, updated_at, consent_given";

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
            "SELECT {SELECT_COLS} FROM oauth_consents
             WHERE user_id = $1 AND client_id = $2
             ORDER BY created_at DESC LIMIT 1"
        )))
        .bind(user_id)
        .bind(client_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn record(&self, input: CreateOauthConsent) -> Result<OauthConsentRow> {
        let row = sqlx::query_as::<_, OauthConsentRow>(AssertSqlSafe(format!(
            "INSERT INTO oauth_consents
                 (client_id, user_id, scopes, consent_given)
             VALUES ($1, $2, $3, $4)
             RETURNING {SELECT_COLS}"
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
            sqlx::query("DELETE FROM oauth_consents WHERE user_id = $1 AND client_id = $2")
                .bind(user_id)
                .bind(client_id)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected())
    }
}
