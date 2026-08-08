use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// Single-use token store. Better Auth uses this for email verification and
/// password reset; `identifier` is typically the user's email or user id, and
/// `value` is the hashed token.
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationRow {
    pub id: Uuid,
    pub identifier: String,
    pub value: String,
    #[serde(rename = "expiresAt", alias = "expires_at")]
    pub expires_at: DateTime<Utc>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Insert input for [`Verifications::create`].
#[derive(Debug, Clone)]
pub struct CreateVerification {
    pub identifier: String,
    pub value: String,
    pub expires_at: DateTime<Utc>,
}

/// Query builder over the `verifications` table. Cheap to construct per
/// request.
#[derive(Clone)]
pub struct Verifications {
    db: Arc<dyn Database>,
}

impl Verifications {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn create(&self, input: CreateVerification) -> Result<VerificationRow> {
        let rows = self
            .db
            .query_as::<VerificationRow>(
                "WITH inserted AS (
                     INSERT INTO verifications (identifier, value, expires_at)
                     VALUES ($1, $2, $3::timestamptz)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.identifier),
                    json!(input.value),
                    json!(input.expires_at),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Backend("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// Look up by hashed token value; verification tokens are not reusable by
    /// identifier alone — the caller must already know the token.
    pub async fn find_by_value(&self, value: &str) -> Result<Option<VerificationRow>> {
        let rows = self
            .db
            .query_as::<VerificationRow>(
                "SELECT to_jsonb(v) FROM verifications v WHERE v.value = $1",
                &[json!(value)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Atomically consume a verification token: returns the row if the value
    /// matches and is unexpired, while deleting it in the same statement.
    pub async fn consume(&self, value: &str) -> Result<Option<VerificationRow>> {
        let rows = self
            .db
            .query_as::<VerificationRow>(
                "WITH deleted AS (
                     DELETE FROM verifications
                     WHERE value = $1 AND expires_at > now()
                     RETURNING *
                 )
                 SELECT to_jsonb(deleted) FROM deleted",
                &[json!(value)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM verifications WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    pub async fn purge_expired(&self) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM verifications WHERE expires_at < now() RETURNING to_jsonb(id)",
                &[],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}
