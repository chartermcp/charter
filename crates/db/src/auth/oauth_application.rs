use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// OIDC client registration row. Created by RFC 7591 dynamic-registration as
/// well as manual admin entries.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OauthApplicationRow {
    pub id: Uuid,
    pub name: String,
    pub icon: Option<String>,
    /// JSON-encoded RFC 7591 metadata (text per Better Auth schema).
    pub metadata: Option<String>,
    #[serde(rename = "clientId", alias = "client_id")]
    pub client_id: String,
    /// Hashed `client_secret` (e.g. argon2). NULL for public clients.
    #[serde(rename = "clientSecret", alias = "client_secret")]
    pub client_secret: Option<String>,
    /// JSON array of redirect URIs, stored as text per Better Auth schema.
    #[serde(rename = "redirectUrls", alias = "redirect_urls")]
    pub redirect_urls: String,
    /// Client type: "web" | "native" | "user-agent-based" | "public".
    #[serde(rename = "type")]
    pub r#type: String,
    pub disabled: Option<bool>,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Option<Uuid>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Insert input for [`OauthApplications::create`].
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

/// Query builder over the `oauth_applications` table.
#[derive(Clone)]
pub struct OauthApplications {
    db: Arc<dyn Database>,
}

impl OauthApplications {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn find_by_client_id(&self, client_id: &str) -> Result<Option<OauthApplicationRow>> {
        let rows = self
            .db
            .query_as::<OauthApplicationRow>(
                "SELECT to_jsonb(o) FROM oauth_applications o WHERE o.client_id = $1",
                &[json!(client_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateOauthApplication) -> Result<OauthApplicationRow> {
        let rows = self
            .db
            .query_as::<OauthApplicationRow>(
                "WITH inserted AS (
                     INSERT INTO oauth_applications
                         (name, icon, metadata, client_id, client_secret,
                          redirect_urls, type, user_id)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8::uuid)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.icon),
                    json!(input.metadata),
                    json!(input.client_id),
                    json!(input.client_secret),
                    json!(input.redirect_urls),
                    json!(input.r#type),
                    json!(input.user_id),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn disable(&self, id: Uuid) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE oauth_applications SET disabled = true, updated_at = now() \
                 WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM oauth_applications WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
