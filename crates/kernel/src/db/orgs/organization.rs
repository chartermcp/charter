use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::Result;
use crate::db::{Database, DatabaseError, DatabaseExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationRow {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct CreateOrganization {
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateOrganization {
    pub name: Option<String>,
    pub slug: Option<String>,
}

#[derive(Clone)]
pub struct Organizations {
    db: Arc<dyn Database>,
}

impl Organizations {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<OrganizationRow>> {
        let rows = self
            .db
            .query_as::<OrganizationRow>(
                "SELECT to_jsonb(o) FROM metadata_organizations o WHERE o.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_slug(&self, slug: &str) -> Result<Option<OrganizationRow>> {
        let rows = self
            .db
            .query_as::<OrganizationRow>(
                "SELECT to_jsonb(o) FROM metadata_organizations o WHERE o.slug = $1",
                &[json!(slug)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list(&self, limit: i64, offset: i64) -> Result<Vec<OrganizationRow>> {
        let rows = self
            .db
            .query_as::<OrganizationRow>(
                "SELECT to_jsonb(o) FROM metadata_organizations o \
                 ORDER BY o.created_at DESC, o.id DESC LIMIT $1 OFFSET $2",
                &[json!(limit), json!(offset)],
            )
            .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateOrganization) -> Result<OrganizationRow> {
        let rows = self
            .db
            .query_as::<OrganizationRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_organizations (name, slug)
                     VALUES ($1, $2)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[json!(input.name), json!(input.slug)],
            )
            .await?;
        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("organization insert returned no row".into()).into()
        })
    }

    pub async fn update(
        &self,
        id: Uuid,
        input: UpdateOrganization,
    ) -> Result<Option<OrganizationRow>> {
        let rows = self
            .db
            .query_as::<OrganizationRow>(
                "WITH updated AS (
                     UPDATE metadata_organizations SET
                       name = COALESCE($2, name),
                       slug = COALESCE($3, slug),
                       updated_at = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id), json!(input.name), json!(input.slug)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_organizations WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
