use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// An IdP identity bound to an [`AdminRow`](super::AdminRow).
///
/// `(issuer, subject)` is the durable identifier — email is snapshotted at link
/// time for the audit trail only and never re-checked, since an address can be
/// reassigned to a different person while `sub` cannot.
///
/// A separate table rather than columns on `admins` so one operator can hold
/// identities at more than one issuer, and so uniqueness is global: the same
/// `(issuer, subject)` can never be claimed by two admins.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminIdentityRow {
    pub id: Uuid,
    #[serde(rename = "adminId", alias = "admin_id")]
    pub admin_id: Uuid,
    pub issuer: String,
    pub subject: String,
    /// The verified address at link time. Audit only.
    pub email: String,
    #[serde(rename = "linkedAt", alias = "linked_at")]
    pub linked_at: DateTime<Utc>,
}

/// Insert input for [`AdminIdentities::link`].
#[derive(Debug, Clone)]
pub struct LinkAdminIdentity {
    pub admin_id: Uuid,
    pub issuer: String,
    pub subject: String,
    pub email: String,
}

/// Query builder over the `admin_identities` table.
#[derive(Clone)]
pub struct AdminIdentities {
    db: Arc<dyn Database>,
}

impl AdminIdentities {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// The normal login lookup: resolve a token's `(iss, sub)` to an admin
    /// without consulting its email claim at all.
    pub async fn find(&self, issuer: &str, subject: &str) -> Result<Option<AdminIdentityRow>> {
        let rows = self
            .db
            .query_as::<AdminIdentityRow>(
                "SELECT to_jsonb(i) FROM metadata_admin_identities i \
                 WHERE i.issuer = $1 AND i.subject = $2",
                &[json!(issuer), json!(subject)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list_for_admin(&self, admin_id: Uuid) -> Result<Vec<AdminIdentityRow>> {
        self.db
            .query_as::<AdminIdentityRow>(
                "SELECT to_jsonb(i) FROM metadata_admin_identities i \
                 WHERE i.admin_id = $1::uuid ORDER BY i.linked_at",
                &[json!(admin_id)],
            )
            .await
            .map_err(Into::into)
    }

    /// Bind `(issuer, subject)` to an admin.
    ///
    /// The `UNIQUE (issuer, subject)` constraint surfaces as a unique-violation
    /// rather than silently rebinding, so an identity already claimed by one
    /// admin can never be transferred to another by a login.
    pub async fn link(&self, input: LinkAdminIdentity) -> Result<AdminIdentityRow> {
        let rows = self
            .db
            .query_as::<AdminIdentityRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_admin_identities (admin_id, issuer, subject, email)
                     VALUES ($1::uuid, $2, $3, $4)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.admin_id),
                    json!(input.issuer),
                    json!(input.subject),
                    json!(input.email),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// How many identities an admin already holds.
    ///
    /// Gates automatic linking: a pre-created row with zero identities is an
    /// unclaimed invitation, so the first verified login may claim it. Once it
    /// holds one, attaching another by email match is refused — otherwise a
    /// second issuer (or a compromised one) sharing the address could bind
    /// itself to an existing operator.
    pub async fn count_for_admin(&self, admin_id: Uuid) -> Result<usize> {
        let rows = self
            .db
            .execute(
                "SELECT to_jsonb(i.id) FROM metadata_admin_identities i WHERE i.admin_id = $1::uuid",
                &[json!(admin_id)],
            )
            .await?;
        Ok(rows.len())
    }

    pub async fn unlink(&self, issuer: &str, subject: &str) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_admin_identities WHERE issuer = $1 AND subject = $2 \
                 RETURNING to_jsonb(id)",
                &[json!(issuer), json!(subject)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
