use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_ACCEPTED: &str = "accepted";
pub const STATUS_CANCELLED: &str = "cancelled";
pub const STATUS_EXPIRED: &str = "expired";

/// Admin-issued, one-time invitation row. `token_hash` is the SHA-256(base64url)
/// of the plaintext token shipped in the invitation URL.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvitationRow {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role: Option<String>,
    /// JSON-encoded user metadata (text per Better-Auth-style schema).
    pub data: Option<String>,
    #[serde(rename = "tokenHash", alias = "token_hash")]
    pub token_hash: String,
    pub status: String,
    #[serde(rename = "expiresAt", alias = "expires_at")]
    pub expires_at: DateTime<Utc>,
    #[serde(rename = "acceptedAt", alias = "accepted_at")]
    pub accepted_at: Option<DateTime<Utc>>,
    #[serde(rename = "invitedById", alias = "invited_by_id")]
    pub invited_by_id: Option<Uuid>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Insert input for [`Invitations::create`].
#[derive(Debug, Clone)]
pub struct CreateInvitation {
    pub email: String,
    pub name: String,
    pub role: Option<String>,
    pub data: Option<String>,
    pub token_hash: String,
    pub expires_at: DateTime<Utc>,
    pub invited_by_id: Option<Uuid>,
}

/// Query builder over the `invitations` table.
#[derive(Clone)]
pub struct Invitations {
    db: Arc<dyn Database>,
}

impl Invitations {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "SELECT to_jsonb(i) FROM invitations i WHERE i.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_token_hash(&self, token_hash: &str) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "SELECT to_jsonb(i) FROM invitations i WHERE i.token_hash = $1",
                &[json!(token_hash)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// List invitations, optionally filtered by status; `None` = no filter.
    pub async fn list(&self, status: Option<&str>) -> Result<Vec<InvitationRow>> {
        let rows = match status {
            Some(s) => {
                self.db
                    .query_as::<InvitationRow>(
                        "SELECT to_jsonb(i) FROM invitations i \
                         WHERE i.status = $1 ORDER BY i.created_at DESC",
                        &[json!(s)],
                    )
                    .await?
            }
            None => {
                self.db
                    .query_as::<InvitationRow>(
                        "SELECT to_jsonb(i) FROM invitations i ORDER BY i.created_at DESC",
                        &[],
                    )
                    .await?
            }
        };
        Ok(rows)
    }

    pub async fn create(&self, input: CreateInvitation) -> Result<InvitationRow> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                "WITH inserted AS (
                     INSERT INTO invitations
                         (email, name, role, data, token_hash, expires_at, invited_by_id)
                     VALUES ($1, $2, $3, $4, $5, $6::timestamptz, $7::uuid)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.email.to_lowercase()),
                    json!(input.name),
                    json!(input.role),
                    json!(input.data),
                    json!(input.token_hash),
                    json!(input.expires_at),
                    json!(input.invited_by_id),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// Rotate the token + extend the expiry (used by /resend).
    pub async fn rotate_token(
        &self,
        id: Uuid,
        new_token_hash: &str,
        new_expires_at: DateTime<Utc>,
    ) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                &format!(
                    "WITH updated AS (
                         UPDATE invitations
                         SET token_hash = $2, expires_at = $3::timestamptz, updated_at = now(),
                             status = '{STATUS_PENDING}'
                         WHERE id = $1::uuid
                         RETURNING *
                     )
                     SELECT to_jsonb(updated) FROM updated"
                ),
                &[json!(id), json!(new_token_hash), json!(new_expires_at)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn mark_accepted(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                &format!(
                    "WITH updated AS (
                         UPDATE invitations
                         SET status = '{STATUS_ACCEPTED}', accepted_at = now(), updated_at = now()
                         WHERE id = $1::uuid AND status = '{STATUS_PENDING}'
                         RETURNING *
                     )
                     SELECT to_jsonb(updated) FROM updated"
                ),
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn mark_cancelled(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let rows = self
            .db
            .query_as::<InvitationRow>(
                &format!(
                    "WITH updated AS (
                         UPDATE invitations
                         SET status = '{STATUS_CANCELLED}', updated_at = now()
                         WHERE id = $1::uuid AND status = '{STATUS_PENDING}'
                         RETURNING *
                     )
                     SELECT to_jsonb(updated) FROM updated"
                ),
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Sweep `pending` rows whose `expires_at` has passed into `expired`.
    pub async fn mark_expired(&self) -> Result<u64> {
        let updated = self
            .db
            .execute(
                &format!(
                    "UPDATE invitations
                     SET status = '{STATUS_EXPIRED}', updated_at = now()
                     WHERE status = '{STATUS_PENDING}' AND expires_at < now()
                     RETURNING to_jsonb(id)"
                ),
                &[],
            )
            .await?;
        Ok(u64::try_from(updated.len()).unwrap_or(u64::MAX))
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM invitations WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
