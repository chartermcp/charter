use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_ACCEPTED: &str = "accepted";
pub const STATUS_CANCELLED: &str = "cancelled";
pub const STATUS_EXPIRED: &str = "expired";

/// Admin-issued, one-time invitation row. `tokenHash` is the SHA-256(base64url)
/// of the plaintext token shipped in the invitation URL.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct InvitationRow {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role: Option<String>,
    /// JSON-encoded user metadata (text per Better-Auth-style schema).
    pub data: Option<String>,
    #[sqlx(rename = "tokenHash")]
    #[serde(rename = "tokenHash")]
    pub token_hash: String,
    pub status: String,
    #[sqlx(rename = "expiresAt")]
    #[serde(rename = "expiresAt")]
    pub expires_at: DateTime<Utc>,
    #[sqlx(rename = "acceptedAt")]
    #[serde(rename = "acceptedAt")]
    pub accepted_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "invitedById")]
    #[serde(rename = "invitedById")]
    pub invited_by_id: Option<Uuid>,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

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

const SELECT_COLS: &str = r#"id, email, name, role, data, "tokenHash", status, "expiresAt", "acceptedAt", "invitedById", "createdAt", "updatedAt""#;

#[derive(Debug, Clone)]
pub struct Invitations {
    pool: PgPool,
}

impl Invitations {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let row = sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "_userInvitations" WHERE id = $1"#
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn find_by_token_hash(&self, token_hash: &str) -> Result<Option<InvitationRow>> {
        let row = sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "_userInvitations" WHERE "tokenHash" = $1"#
        )))
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// List invitations, optionally filtered by status. Use a sentinel like
    /// `None` to include every status (no filter).
    pub async fn list(&self, status: Option<&str>) -> Result<Vec<InvitationRow>> {
        let rows = match status {
            Some(s) => sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
                r#"SELECT {SELECT_COLS} FROM "_userInvitations" WHERE status = $1 ORDER BY "createdAt" DESC"#
            )))
            .bind(s)
            .fetch_all(&self.pool)
            .await?,
            None => sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
                r#"SELECT {SELECT_COLS} FROM "_userInvitations" ORDER BY "createdAt" DESC"#
            )))
            .fetch_all(&self.pool)
            .await?,
        };
        Ok(rows)
    }

    pub async fn create(&self, input: CreateInvitation) -> Result<InvitationRow> {
        let row = sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
            r#"INSERT INTO "_userInvitations"
                 (email, name, role, data, "tokenHash", "expiresAt", "invitedById")
               VALUES ($1, $2, $3, $4, $5, $6, $7)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(input.email.to_lowercase())
        .bind(&input.name)
        .bind(&input.role)
        .bind(&input.data)
        .bind(&input.token_hash)
        .bind(input.expires_at)
        .bind(input.invited_by_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    /// Rotate the token + extend the expiry (used by /resend). Returns the
    /// updated row.
    pub async fn rotate_token(
        &self,
        id: Uuid,
        new_token_hash: &str,
        new_expires_at: DateTime<Utc>,
    ) -> Result<Option<InvitationRow>> {
        let row = sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
            r#"UPDATE "_userInvitations"
               SET "tokenHash" = $2, "expiresAt" = $3, "updatedAt" = now(),
                   status = '{STATUS_PENDING}'
               WHERE id = $1 RETURNING {SELECT_COLS}"#
        )))
        .bind(id)
        .bind(new_token_hash)
        .bind(new_expires_at)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn mark_accepted(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let row = sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
            r#"UPDATE "_userInvitations"
               SET status = '{STATUS_ACCEPTED}', "acceptedAt" = now(), "updatedAt" = now()
               WHERE id = $1 AND status = '{STATUS_PENDING}'
               RETURNING {SELECT_COLS}"#
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn mark_cancelled(&self, id: Uuid) -> Result<Option<InvitationRow>> {
        let row = sqlx::query_as::<_, InvitationRow>(AssertSqlSafe(format!(
            r#"UPDATE "_userInvitations"
               SET status = '{STATUS_CANCELLED}', "updatedAt" = now()
               WHERE id = $1 AND status = '{STATUS_PENDING}'
               RETURNING {SELECT_COLS}"#
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Sweep `pending` rows whose `expiresAt` has passed into `expired`.
    /// Returns the number of rows updated.
    pub async fn mark_expired(&self) -> Result<u64> {
        let result = sqlx::query(AssertSqlSafe(format!(
            r#"UPDATE "_userInvitations"
               SET status = '{STATUS_EXPIRED}', "updatedAt" = now()
               WHERE status = '{STATUS_PENDING}' AND "expiresAt" < now()"#
        )))
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(r#"DELETE FROM "_userInvitations" WHERE id = $1"#)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
