use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::OrgRole;
use crate::Result;
use crate::db::{Database, DatabaseError, DatabaseExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvitationRow {
    pub id: Uuid,
    #[serde(rename = "orgId", alias = "org_id")]
    pub org_id: Uuid,
    pub email: String,
    #[serde(rename = "orgRole", alias = "org_role")]
    pub org_role: String,
    #[serde(rename = "tokenHash", alias = "token_hash")]
    pub token_hash: String,
    #[serde(rename = "invitedBy", alias = "invited_by")]
    pub invited_by: Option<Uuid>,
    #[serde(rename = "expiresAt", alias = "expires_at")]
    pub expires_at: DateTime<Utc>,
    #[serde(rename = "acceptedAt", alias = "accepted_at")]
    pub accepted_at: Option<DateTime<Utc>>,
    #[serde(rename = "revokedAt", alias = "revoked_at")]
    pub revoked_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
}

impl InvitationRow {
    #[must_use]
    pub fn is_pending(&self, now: DateTime<Utc>) -> bool {
        self.accepted_at.is_none() && self.revoked_at.is_none() && self.expires_at > now
    }

    #[must_use]
    pub fn role(&self) -> Option<OrgRole> {
        OrgRole::parse(&self.org_role)
    }
}

#[derive(Debug, Clone)]
pub struct CreateInvitation {
    pub org_id: Uuid,
    pub email: String,
    pub org_role: OrgRole,
    pub token_hash: String,
    pub invited_by: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct Invitations {
    db: Arc<dyn Database>,
}

impl Invitations {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list_pending_for_org(&self, org_id: Uuid) -> Result<Vec<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "SELECT to_jsonb(i) FROM metadata_invitations i \
                 WHERE i.org_id = $1::uuid \
                   AND i.accepted_at IS NULL \
                   AND i.revoked_at IS NULL \
                   AND i.expires_at > now() \
                 ORDER BY i.created_at DESC, i.id DESC",
                &[json!(org_id)],
            )
            .await?;
        Ok(rows)
    }

    pub async fn find_by_token_hash(&self, token_hash: &str) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "SELECT to_jsonb(i) FROM metadata_invitations i WHERE i.token_hash = $1",
                &[json!(token_hash)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "SELECT to_jsonb(i) FROM metadata_invitations i WHERE i.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateInvitation) -> Result<InvitationRow> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_invitations
                       (org_id, email, org_role, token_hash, invited_by, expires_at)
                     VALUES ($1::uuid, $2, $3, $4, $5::uuid, $6)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.org_id),
                    json!(input.email),
                    json!(input.org_role.as_str()),
                    json!(input.token_hash),
                    json!(input.invited_by),
                    json!(input.expires_at),
                ],
            )
            .await?;
        rows.into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("invitation insert returned no row".into()).into())
    }

    pub async fn mark_accepted(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "WITH updated AS (
                     UPDATE metadata_invitations SET accepted_at = now()
                     WHERE id = $1::uuid AND accepted_at IS NULL AND revoked_at IS NULL
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn revoke(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "WITH updated AS (
                     UPDATE metadata_invitations SET revoked_at = now()
                     WHERE id = $1::uuid AND accepted_at IS NULL AND revoked_at IS NULL
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn update_token(
        &self,
        id: Uuid,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "WITH updated AS (
                     UPDATE metadata_invitations
                     SET token_hash = $2, expires_at = $3, revoked_at = NULL
                     WHERE id = $1::uuid AND accepted_at IS NULL
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id), json!(token_hash), json!(expires_at)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }
}
