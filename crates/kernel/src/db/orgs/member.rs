use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::Result;
use crate::db::{Database, DatabaseError, DatabaseExt};

/// Membership role inside an organization (not a `/v1` permission role).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrgRole {
    Owner,
    Admin,
    Member,
}

impl OrgRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            _ => None,
        }
    }

    #[must_use]
    pub const fn can_manage(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemberRow {
    pub id: Uuid,
    #[serde(rename = "orgId", alias = "org_id")]
    pub org_id: Uuid,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Uuid,
    #[serde(rename = "orgRole", alias = "org_role")]
    pub org_role: String,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
}

impl MemberRow {
    #[must_use]
    pub fn role(&self) -> Option<OrgRole> {
        OrgRole::parse(&self.org_role)
    }
}

#[derive(Debug, Clone)]
pub struct CreateMember {
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub org_role: OrgRole,
}

#[derive(Clone)]
pub struct Members {
    db: Arc<dyn Database>,
}

impl Members {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn list_for_org(&self, org_id: Uuid) -> Result<Vec<MemberRow>> {
        let rows = self
            .db
            .query_as::<MemberRow>(
                "SELECT to_jsonb(m) FROM metadata_organization_members m \
                 WHERE m.org_id = $1::uuid ORDER BY m.created_at ASC, m.id ASC",
                &[json!(org_id)],
            )
            .await?;
        Ok(rows)
    }

    /// Memberships for one user (org list for non-operators).
    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<MemberRow>> {
        let rows = self
            .db
            .query_as::<MemberRow>(
                "SELECT to_jsonb(m) FROM metadata_organization_members m \
                 WHERE m.user_id = $1::uuid ORDER BY m.created_at ASC, m.id ASC",
                &[json!(user_id)],
            )
            .await?;
        Ok(rows)
    }

    pub async fn get(&self, org_id: Uuid, user_id: Uuid) -> Result<Option<MemberRow>> {
        let rows = self
            .db
            .query_as::<MemberRow>(
                "SELECT to_jsonb(m) FROM metadata_organization_members m \
                 WHERE m.org_id = $1::uuid AND m.user_id = $2::uuid",
                &[json!(org_id), json!(user_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn create(&self, input: CreateMember) -> Result<MemberRow> {
        let rows = self
            .db
            .query_as::<MemberRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_organization_members (org_id, user_id, org_role)
                     VALUES ($1::uuid, $2::uuid, $3)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.org_id),
                    json!(input.user_id),
                    json!(input.org_role.as_str()),
                ],
            )
            .await?;
        rows.into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("member insert returned no row".into()).into())
    }

    pub async fn set_role(
        &self,
        org_id: Uuid,
        user_id: Uuid,
        role: OrgRole,
    ) -> Result<Option<MemberRow>> {
        let rows = self
            .db
            .query_as::<MemberRow>(
                "WITH updated AS (
                     UPDATE metadata_organization_members SET org_role = $3
                     WHERE org_id = $1::uuid AND user_id = $2::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(org_id), json!(user_id), json!(role.as_str())],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn remove(&self, org_id: Uuid, user_id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_organization_members \
                 WHERE org_id = $1::uuid AND user_id = $2::uuid \
                 RETURNING to_jsonb(id)",
                &[json!(org_id), json!(user_id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
