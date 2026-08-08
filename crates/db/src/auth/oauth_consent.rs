use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// Records that a user has granted (or refused) a set of scopes to a client.
/// `consent_given` distinguishes a positive consent from a "deny remember" row.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OauthConsentRow {
    pub id: Uuid,
    #[serde(rename = "clientId", alias = "client_id")]
    pub client_id: String,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Uuid,
    pub scopes: String,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
    #[serde(rename = "consentGiven", alias = "consent_given")]
    pub consent_given: bool,
}

/// Insert input for [`OauthConsents::record`].
#[derive(Debug, Clone)]
pub struct CreateOauthConsent {
    pub client_id: String,
    pub user_id: Uuid,
    pub scopes: String,
    pub consent_given: bool,
}

/// Query builder over the `oauth_consents` table.
#[derive(Clone)]
pub struct OauthConsents {
    db: Arc<dyn Database>,
}

impl OauthConsents {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Most recent consent for this (user, client) pair, if any.
    pub async fn find_latest(
        &self,
        user_id: Uuid,
        client_id: &str,
    ) -> Result<Option<OauthConsentRow>> {
        let rows = self
            .db
            .query_as::<OauthConsentRow>(
                "SELECT to_jsonb(c) FROM oauth_consents c
                 WHERE c.user_id = $1::uuid AND c.client_id = $2
                 ORDER BY c.created_at DESC LIMIT 1",
                &[json!(user_id), json!(client_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn record(&self, input: CreateOauthConsent) -> Result<OauthConsentRow> {
        let rows = self
            .db
            .query_as::<OauthConsentRow>(
                "WITH inserted AS (
                     INSERT INTO oauth_consents
                         (client_id, user_id, scopes, consent_given)
                     VALUES ($1, $2::uuid, $3, $4::boolean)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.client_id),
                    json!(input.user_id),
                    json!(input.scopes),
                    json!(input.consent_given),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn revoke(&self, user_id: Uuid, client_id: &str) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM oauth_consents WHERE user_id = $1::uuid AND client_id = $2 \
                 RETURNING to_jsonb(id)",
                &[json!(user_id), json!(client_id)],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}
