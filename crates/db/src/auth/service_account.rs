use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// A non-human identity that owns API keys.
///
/// Unlike a user it has no password, session, or email, and nothing about it is
/// tied to a person — so offboarding a human never silently revokes an
/// integration. `role` is matched against `metadata_permissions.role` exactly as
/// `metadata_users.role` is, which is what lets the authorization engine stay unchanged.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceAccountRow {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub role: String,
    pub disabled: bool,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Insert input for [`ServiceAccounts::create`].
#[derive(Debug, Clone)]
pub struct CreateServiceAccount {
    pub name: String,
    pub description: Option<String>,
    pub role: String,
}

/// Query builder over the `service_accounts` table.
#[derive(Clone)]
pub struct ServiceAccounts {
    db: Arc<dyn Database>,
}

impl ServiceAccounts {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Fetch by id, including disabled accounts — callers decide what a
    /// disabled account means for them.
    pub async fn get(&self, id: Uuid) -> Result<Option<ServiceAccountRow>> {
        let rows = self
            .db
            .query_as::<ServiceAccountRow>(
                "SELECT to_jsonb(s) FROM metadata_service_accounts s WHERE s.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_name(&self, name: &str) -> Result<Option<ServiceAccountRow>> {
        let rows = self
            .db
            .query_as::<ServiceAccountRow>(
                "SELECT to_jsonb(s) FROM metadata_service_accounts s WHERE s.name = $1",
                &[json!(name)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list(&self) -> Result<Vec<ServiceAccountRow>> {
        self.db
            .query_as::<ServiceAccountRow>(
                "SELECT to_jsonb(s) FROM metadata_service_accounts s ORDER BY s.name",
                &[],
            )
            .await
            .map_err(Into::into)
    }

    pub async fn create(&self, input: CreateServiceAccount) -> Result<ServiceAccountRow> {
        let rows = self
            .db
            .query_as::<ServiceAccountRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_service_accounts (name, description, role)
                     VALUES ($1, $2, $3)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.description),
                    json!(input.role),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// Flip `disabled`. Existing keys stay in the table but stop
    /// authenticating, so a disable is reversible in a way a delete is not.
    pub async fn set_disabled(&self, id: Uuid, disabled: bool) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_service_accounts SET disabled = $2::boolean, updated_at = now() \
                 WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id), json!(disabled)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    /// Delete the account and, by `ON DELETE CASCADE`, every key it owns.
    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_service_accounts WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
