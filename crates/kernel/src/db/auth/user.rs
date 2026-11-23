use std::sync::Arc;

use crate::types::Patch;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt, Result};

/// A user row. Serializes as Better-Auth's camelCase wire format but
/// deserializes from the port's `snake_case` `to_jsonb(row)` projection via
/// `#[serde(alias = ...)]` on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRow {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    #[serde(rename = "emailVerified", alias = "email_verified")]
    pub email_verified: bool,
    pub image: Option<String>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
    pub role: Option<String>,
    pub banned: Option<bool>,
    #[serde(rename = "banReason", alias = "ban_reason")]
    pub ban_reason: Option<String>,
    #[serde(rename = "banExpires", alias = "ban_expires")]
    pub ban_expires: Option<DateTime<Utc>>,
    #[serde(rename = "adminSince", alias = "admin_since")]
    pub admin_since: Option<DateTime<Utc>>,
    /// Bumped when bans, roles, passwords, or sign-out-all invalidate access tokens.
    #[serde(default, rename = "tokenVersion", alias = "token_version")]
    pub token_version: i64,
}

impl UserRow {
    /// Permanent bans (`ban_expires` is null) and unexpired timed bans both
    /// lock the account. A past expiry is leftover state, not an active lock.
    #[must_use]
    pub fn is_actively_banned(&self) -> bool {
        self.banned == Some(true) && self.ban_expires.is_none_or(|expires| expires > Utc::now())
    }

    /// Whether the user is a control-plane operator, independent of `role`.
    #[must_use]
    pub const fn is_admin(&self) -> bool {
        self.admin_since.is_some()
    }
}

/// Insert input for [`Users::create`].
#[derive(Debug, Clone, Default)]
pub struct CreateUser {
    pub name: String,
    pub email: String,
    pub email_verified: Option<bool>,
    pub image: Option<String>,
    pub role: Option<String>,
}

/// Patch input for [`Users::update`]. `admin_since` is absent on purpose:
/// [`Users::set_admin_since`] is the only writer.
#[derive(Debug, Clone, Default)]
pub struct UpdateUser {
    pub name: Option<String>,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub image: Patch<String>,
    pub role: Patch<String>,
    pub banned: Patch<bool>,
    pub ban_reason: Patch<String>,
    pub ban_expires: Patch<DateTime<Utc>>,
}

/// Query builder over the `users` table.
#[derive(Clone)]
pub struct Users {
    db: Arc<dyn Database>,
}

impl Users {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<UserRow>> {
        let rows = self
            .db
            .query_as::<UserRow>(
                "SELECT to_jsonb(u) FROM metadata_users u WHERE u.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_email(&self, email: &str) -> Result<Option<UserRow>> {
        let rows = self
            .db
            .query_as::<UserRow>(
                "SELECT to_jsonb(u) FROM metadata_users u WHERE lower(u.email) = lower($1)",
                &[json!(email)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list(&self, limit: i64, offset: i64) -> Result<Vec<UserRow>> {
        let rows = self
            .db
            .query_as::<UserRow>(
                "SELECT to_jsonb(u) FROM metadata_users u ORDER BY u.created_at DESC, u.id DESC LIMIT $1 OFFSET $2",
                &[json!(limit), json!(offset)],
            )
            .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateUser) -> Result<UserRow> {
        let id = Uuid::new_v4();
        let rows = self
            .db
            .query_as::<UserRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_users (id, name, email, email_verified, image, role)
                     VALUES ($1::uuid, $2, $3, COALESCE($4::boolean, false), $5, $6)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(id),
                    json!(input.name),
                    json!(input.email),
                    json!(input.email_verified),
                    json!(input.image),
                    json!(input.role),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into()
        })
    }

    pub async fn update(&self, id: Uuid, input: UpdateUser) -> Result<Option<UserRow>> {
        let (image_set, image_value) = input.image.into_sql();
        let (role_set, role_value) = input.role.into_sql();
        let (banned_set, banned_value) = input.banned.into_sql();
        let (ban_reason_set, ban_reason_value) = input.ban_reason.into_sql();
        let (ban_expires_set, ban_expires_value) = input.ban_expires.into_sql();
        // Role or ban changes must invalidate outstanding access tokens.
        let bump_token_version = role_set || banned_set || ban_reason_set || ban_expires_set;

        let rows = self
            .db
            .query_as::<UserRow>(
                "WITH updated AS (
                     UPDATE metadata_users SET
                         name           = COALESCE($2, name),
                         email          = COALESCE($3, email),
                         email_verified = COALESCE($4::boolean, email_verified),
                         image          = CASE WHEN $5  THEN $6  ELSE image       END,
                         role           = CASE WHEN $7  THEN $8  ELSE role        END,
                         banned         = CASE WHEN $9  THEN $10::boolean ELSE banned END,
                         ban_reason     = CASE WHEN $11 THEN $12 ELSE ban_reason  END,
                         ban_expires    = CASE WHEN $13 THEN $14::timestamptz ELSE ban_expires END,
                         token_version  = CASE WHEN $15 THEN token_version + 1 ELSE token_version END,
                         updated_at     = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[
                    json!(id),
                    json!(input.name),
                    json!(input.email),
                    json!(input.email_verified),
                    json!(image_set),
                    json!(image_value),
                    json!(role_set),
                    json!(role_value),
                    json!(banned_set),
                    json!(banned_value),
                    json!(ban_reason_set),
                    json!(ban_reason_value),
                    json!(ban_expires_set),
                    json!(ban_expires_value),
                    json!(bump_token_version),
                ],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Invalidate every outstanding access token for this user.
    pub async fn bump_token_version(&self, id: Uuid) -> Result<Option<UserRow>> {
        let rows = self
            .db
            .query_as::<UserRow>(
                "WITH updated AS (
                     UPDATE metadata_users
                     SET token_version = token_version + 1, updated_at = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Grant operator access with `Some(at)` or revoke it with `None`, returning
    /// the updated row, or `None` when no user has that id.
    pub async fn set_admin_since(
        &self,
        id: Uuid,
        at: Option<DateTime<Utc>>,
    ) -> Result<Option<UserRow>> {
        let rows = self
            .db
            .query_as::<UserRow>(
                "WITH updated AS (
                     UPDATE metadata_users
                     SET admin_since = $2::timestamptz, updated_at = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id), json!(at)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Every operator, oldest grant first.
    pub async fn list_admins(&self) -> Result<Vec<UserRow>> {
        self.db
            .query_as::<UserRow>(
                "SELECT to_jsonb(u) FROM metadata_users u \
                 WHERE u.admin_since IS NOT NULL ORDER BY u.admin_since",
                &[],
            )
            .await
            .map_err(Into::into)
    }

    /// Users with no credential row, ordered by email: they cannot sign in, so
    /// they are machine identities that only carry API keys.
    pub async fn list_without_credentials(&self) -> Result<Vec<UserRow>> {
        self.db
            .query_as::<UserRow>(
                "SELECT to_jsonb(u) FROM metadata_users u \
                 WHERE NOT EXISTS (SELECT 1 FROM metadata_accounts a WHERE a.user_id = u.id) \
                 ORDER BY u.email",
                &[],
            )
            .await
            .map_err(Into::into)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_users WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;

    use super::UserRow;

    fn fixture() -> UserRow {
        UserRow {
            id: "9f7f6f1e-9c7b-4a3a-9e3a-1f8f6f1e9c7b".parse().unwrap(),
            name: "Ada Lovelace".to_owned(),
            email: "ada@example.com".to_owned(),
            email_verified: true,
            image: None,
            created_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            updated_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            role: Some("admin".to_owned()),
            banned: Some(false),
            ban_reason: None,
            ban_expires: None,
            admin_since: None,
            token_version: 0,
        }
    }

    #[test]
    fn serializes_camel_case_for_the_better_auth_wire_format() {
        let value = serde_json::to_value(fixture()).unwrap();
        let obj = value.as_object().unwrap();
        assert!(obj.contains_key("emailVerified"));
        assert!(obj.contains_key("createdAt"));
        assert!(obj.contains_key("updatedAt"));
        assert!(obj.contains_key("banReason"));
        assert!(obj.contains_key("banExpires"));
        assert!(!obj.contains_key("email_verified"));
        assert!(!obj.contains_key("ban_expires"));
    }

    #[test]
    fn deserializes_from_the_ports_snake_case_projection() {
        let projected = json!({
            "id": "9f7f6f1e-9c7b-4a3a-9e3a-1f8f6f1e9c7b",
            "name": "Ada Lovelace",
            "email": "ada@example.com",
            "email_verified": true,
            "image": null,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
            "role": "admin",
            "banned": false,
            "ban_reason": null,
            "ban_expires": null,
        });
        let row: UserRow = serde_json::from_value(projected).unwrap();
        assert_eq!(row.email, "ada@example.com");
        assert!(row.email_verified);
        assert_eq!(row.role.as_deref(), Some("admin"));
    }

    #[test]
    fn admin_since_round_trips_camel_and_snake_case() {
        let granted: chrono::DateTime<Utc> = "2026-02-03T04:05:06Z".parse().unwrap();
        let mut row = fixture();
        row.admin_since = Some(granted);

        let encoded = serde_json::to_value(&row).unwrap();
        let obj = encoded.as_object().unwrap();
        assert!(obj.contains_key("adminSince"));
        assert!(!obj.contains_key("admin_since"));

        let from_camel: UserRow = serde_json::from_value(encoded).unwrap();
        assert_eq!(from_camel.admin_since, Some(granted));

        let projected = json!({
            "id": "9f7f6f1e-9c7b-4a3a-9e3a-1f8f6f1e9c7b",
            "name": "Ada Lovelace",
            "email": "ada@example.com",
            "email_verified": true,
            "image": null,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
            "role": "admin",
            "banned": false,
            "ban_reason": null,
            "ban_expires": null,
            "admin_since": "2026-02-03T04:05:06Z",
        });
        let from_snake: UserRow = serde_json::from_value(projected).unwrap();
        assert_eq!(from_snake.admin_since, Some(granted));
        assert!(from_snake.is_admin());
    }

    #[test]
    fn is_admin_is_false_when_admin_since_is_null() {
        assert!(!fixture().is_admin());
    }

    #[test]
    fn permanent_ban_is_active() {
        let mut row = fixture();
        row.banned = Some(true);
        row.ban_expires = None;
        assert!(row.is_actively_banned());
    }

    #[test]
    fn timed_ban_in_the_future_is_active() {
        let mut row = fixture();
        row.banned = Some(true);
        row.ban_expires = Some(Utc::now() + chrono::Duration::hours(1));
        assert!(row.is_actively_banned());
    }

    #[test]
    fn timed_ban_in_the_past_is_not_active() {
        let mut row = fixture();
        row.banned = Some(true);
        row.ban_expires = Some(Utc::now() - chrono::Duration::hours(1));
        assert!(!row.is_actively_banned());
    }

    #[test]
    fn unbanned_is_not_active_even_with_a_future_expiry() {
        let mut row = fixture();
        row.banned = Some(false);
        row.ban_expires = Some(Utc::now() + chrono::Duration::hours(1));
        assert!(!row.is_actively_banned());
    }
}
