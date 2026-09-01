use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{Database, DatabaseError, DatabaseExt, Result};

/// A control-plane operator, kept separate from `metadata_users` so no edit an end
/// user can make to their own record — including `metadata_users.role` — can grant
/// operator access.
///
/// A row must exist before its first sign-in; admins are never created by a
/// login, so creating one is always an explicit grant of access.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminRow {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    pub disabled: bool,
    /// argon2id hash, used **only** by the `charter dev` local-issuer login.
    /// `None` for every admin that authenticates through a real IdP.
    ///
    /// Skipped on serialize so a hash can't leak through a response body that
    /// happens to include an admin.
    #[serde(rename = "passwordHash", alias = "password_hash", skip_serializing)]
    pub password_hash: Option<String>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Insert input for [`Admins::create`].
#[derive(Debug, Clone)]
pub struct CreateAdmin {
    pub name: String,
    pub email: String,
    /// Pre-hashed; this layer never sees a plaintext password.
    pub password_hash: Option<String>,
}

/// Query builder over the `admins` table.
#[derive(Clone)]
pub struct Admins {
    db: Arc<dyn Database>,
}

impl Admins {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<AdminRow>> {
        let rows = self
            .db
            .query_as::<AdminRow>(
                "SELECT to_jsonb(a) FROM metadata_admins a WHERE a.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Look up by email, case-insensitively, matching `idx_admins_email`.
    ///
    /// Case matters here: an operator who types `Jane@Corp.com` must reach the
    /// row created as `jane@corp.com`, or identity linking would silently miss
    /// and the admin would never be able to sign in.
    pub async fn find_by_email(&self, email: &str) -> Result<Option<AdminRow>> {
        let rows = self
            .db
            .query_as::<AdminRow>(
                "SELECT to_jsonb(a) FROM metadata_admins a WHERE lower(a.email) = lower($1)",
                &[json!(email)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list(&self) -> Result<Vec<AdminRow>> {
        self.db
            .query_as::<AdminRow>(
                "SELECT to_jsonb(a) FROM metadata_admins a ORDER BY a.email",
                &[],
            )
            .await
            .map_err(Into::into)
    }

    /// Whether any admin exists.
    ///
    /// Drives `charter dev`'s first-run seeding, which must not fire against a
    /// database that already has operators.
    pub async fn any_exist(&self) -> Result<bool> {
        let rows = self
            .db
            .execute("SELECT to_jsonb(a.id) FROM metadata_admins a LIMIT 1", &[])
            .await?;
        Ok(!rows.is_empty())
    }

    pub async fn create(&self, input: CreateAdmin) -> Result<AdminRow> {
        let rows = self
            .db
            .query_as::<AdminRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_admins (name, email, password_hash)
                     VALUES ($1, $2, $3)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(input.name),
                    json!(input.email),
                    json!(input.password_hash),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    /// Flip `disabled`.
    ///
    /// Reversible, unlike a delete, and checked on every request rather than
    /// only at login — so revoking an operator doesn't wait for their token to
    /// expire.
    pub async fn set_disabled(&self, id: Uuid, disabled: bool) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_admins SET disabled = $2::boolean, updated_at = now() \
                 WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id), json!(disabled)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    /// Replace the dev-login password hash, or clear it with `None`.
    pub async fn set_password_hash(&self, id: Uuid, password_hash: Option<&str>) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_admins SET password_hash = $2, updated_at = now() \
                 WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id), json!(password_hash)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    /// Delete the admin and, by cascade, its linked identities.
    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_admins WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_row(password_hash: Option<String>) -> AdminRow {
        AdminRow {
            id: Uuid::nil(),
            name: "Jane Doe".to_owned(),
            email: "jane@example.test".to_owned(),
            disabled: false,
            password_hash,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    /// A password hash is a credential; it must never ride out in a serialized row.
    #[test]
    fn the_password_hash_is_never_serialized() {
        let row = sample_row(Some("secret".to_owned()));

        let encoded = serde_json::to_value(&row).expect("serialize");
        assert!(
            encoded.get("passwordHash").is_none(),
            "the hash must not appear in a serialized admin, got: {encoded}"
        );
        assert!(encoded.get("password_hash").is_none());

        let raw = encoded.to_string();
        assert!(
            !raw.contains("secret"),
            "the hash value must not leak anywhere in the serialized admin, got: {raw}"
        );
    }

    #[test]
    fn password_hash_deserializes_from_its_camel_case_rename() {
        let value = json!({
            "id": Uuid::nil(),
            "name": "Jane Doe",
            "email": "jane@example.test",
            "disabled": false,
            "passwordHash": "secret",
            "createdAt": Utc::now(),
            "updatedAt": Utc::now(),
        });

        let row: AdminRow = serde_json::from_value(value).expect("deserialize");
        assert_eq!(row.password_hash.as_deref(), Some("secret"));
    }

    #[test]
    fn password_hash_deserializes_from_its_snake_case_alias() {
        let value = json!({
            "id": Uuid::nil(),
            "name": "Jane Doe",
            "email": "jane@example.test",
            "disabled": false,
            "password_hash": "secret",
            "createdAt": Utc::now(),
            "updatedAt": Utc::now(),
        });

        let row: AdminRow = serde_json::from_value(value).expect("deserialize");
        assert_eq!(row.password_hash.as_deref(), Some("secret"));
    }
}
