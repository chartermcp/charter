use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::Result;
use crate::db::{Database, DatabaseError, DatabaseExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SsoProviderRow {
    pub id: Uuid,
    #[serde(rename = "orgId", alias = "org_id")]
    pub org_id: Uuid,
    pub issuer: String,
    #[serde(rename = "clientId", alias = "client_id")]
    pub client_id: String,
    #[serde(rename = "clientSecret", alias = "client_secret", skip_serializing)]
    pub client_secret: String,
    pub domains: Vec<String>,
    pub enabled: bool,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateSsoProvider {
    pub org_id: Uuid,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub domains: Vec<String>,
    pub enabled: bool,
}

#[derive(Clone)]
pub struct SsoProviders {
    db: Arc<dyn Database>,
}

impl SsoProviders {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get_for_org(&self, org_id: Uuid) -> Result<Option<SsoProviderRow>> {
        let rows = self
            .db
            .query_as::<SsoProviderRow>(
                "SELECT to_jsonb(s) FROM metadata_sso_providers s WHERE s.org_id = $1::uuid",
                &[json!(org_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_email_domain(&self, domain: &str) -> Result<Option<SsoProviderRow>> {
        let rows = self
            .db
            .query_as::<SsoProviderRow>(
                "SELECT to_jsonb(s) FROM metadata_sso_providers s \
                 WHERE s.enabled AND lower($1) = ANY (SELECT lower(d) FROM unnest(s.domains) d)",
                &[json!(domain)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn upsert(&self, input: CreateSsoProvider) -> Result<SsoProviderRow> {
        let rows = self
            .db
            .query_as::<SsoProviderRow>(
                "WITH upserted AS (
                     INSERT INTO metadata_sso_providers
                       (org_id, issuer, client_id, client_secret, domains, enabled)
                     VALUES ($1::uuid, $2, $3, $4, $5, $6)
                     ON CONFLICT (org_id) DO UPDATE SET
                       issuer = EXCLUDED.issuer,
                       client_id = EXCLUDED.client_id,
                       client_secret = EXCLUDED.client_secret,
                       domains = EXCLUDED.domains,
                       enabled = EXCLUDED.enabled,
                       updated_at = now()
                     RETURNING *
                 )
                 SELECT to_jsonb(upserted) FROM upserted",
                &[
                    json!(input.org_id),
                    json!(input.issuer),
                    json!(input.client_id),
                    json!(input.client_secret),
                    json!(input.domains),
                    json!(input.enabled),
                ],
            )
            .await?;
        rows.into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("sso provider upsert returned no row".into()).into())
    }

    pub async fn delete_for_org(&self, org_id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_sso_providers WHERE org_id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(org_id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
