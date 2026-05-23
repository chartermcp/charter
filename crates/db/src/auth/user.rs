use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use crate::Result;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct UserRow {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    #[sqlx(rename = "emailVerified")]
    #[serde(rename = "emailVerified")]
    pub email_verified: bool,
    pub image: Option<String>,
    #[sqlx(rename = "createdAt")]
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[sqlx(rename = "updatedAt")]
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    pub role: Option<String>,
    pub banned: Option<bool>,
    #[sqlx(rename = "banReason")]
    #[serde(rename = "banReason")]
    pub ban_reason: Option<String>,
    #[sqlx(rename = "banExpires")]
    #[serde(rename = "banExpires")]
    pub ban_expires: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct CreateUser {
    pub name: String,
    pub email: String,
    pub email_verified: Option<bool>,
    pub image: Option<String>,
    pub role: Option<String>,
}

/// Outer `Some` means the caller is updating that field; inner `Option` carries
/// the new value (with `None` meaning "set to NULL").
///
/// Bare `Option<bool>` is used for plain scalar updates with no meaningful
/// NULL state.
#[allow(clippy::option_option)] // documented 3-state update encoding (see struct doc)
#[derive(Debug, Clone, Default)]
pub struct UpdateUser {
    pub name: Option<String>,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub image: Option<Option<String>>,
    pub role: Option<Option<String>>,
    pub banned: Option<Option<bool>>,
    pub ban_reason: Option<Option<String>>,
    pub ban_expires: Option<Option<DateTime<Utc>>>,
}

const SELECT_COLS: &str = r#"id, name, email, "emailVerified", image, "createdAt", "updatedAt", role, banned, "banReason", "banExpires""#;

#[derive(Debug, Clone)]
pub struct Users {
    pool: PgPool,
}

impl Users {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<UserRow>> {
        let row = sqlx::query_as::<_, UserRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "user" WHERE id = $1"#
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn find_by_email(&self, email: &str) -> Result<Option<UserRow>> {
        let row = sqlx::query_as::<_, UserRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "user" WHERE lower(email) = lower($1)"#
        )))
        .bind(email)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn list(&self, limit: i64, offset: i64) -> Result<Vec<UserRow>> {
        let rows = sqlx::query_as::<_, UserRow>(AssertSqlSafe(format!(
            r#"SELECT {SELECT_COLS} FROM "user" ORDER BY "createdAt" DESC LIMIT $1 OFFSET $2"#
        )))
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateUser) -> Result<UserRow> {
        let row = sqlx::query_as::<_, UserRow>(AssertSqlSafe(format!(
            r#"INSERT INTO "user" (name, email, "emailVerified", image, role)
               VALUES ($1, $2, COALESCE($3, false), $4, $5)
               RETURNING {SELECT_COLS}"#
        )))
        .bind(&input.name)
        .bind(&input.email)
        .bind(input.email_verified)
        .bind(&input.image)
        .bind(&input.role)
        .fetch_one(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn update(&self, id: Uuid, input: UpdateUser) -> Result<Option<UserRow>> {
        let image_set = input.image.is_some();
        let image_val = input.image.unwrap_or(None);
        let role_set = input.role.is_some();
        let role_val = input.role.unwrap_or(None);
        let banned_set = input.banned.is_some();
        let banned_val = input.banned.unwrap_or(None);
        let ban_reason_set = input.ban_reason.is_some();
        let ban_reason_val = input.ban_reason.unwrap_or(None);
        let ban_expires_set = input.ban_expires.is_some();
        let ban_expires_val = input.ban_expires.unwrap_or(None);

        let row = sqlx::query_as::<_, UserRow>(AssertSqlSafe(format!(
            r#"UPDATE "user" SET
                 name            = COALESCE($2, name),
                 email           = COALESCE($3, email),
                 "emailVerified" = COALESCE($4, "emailVerified"),
                 image           = CASE WHEN $5  THEN $6  ELSE image        END,
                 role            = CASE WHEN $7  THEN $8  ELSE role         END,
                 banned          = CASE WHEN $9  THEN $10 ELSE banned       END,
                 "banReason"     = CASE WHEN $11 THEN $12 ELSE "banReason"  END,
                 "banExpires"    = CASE WHEN $13 THEN $14 ELSE "banExpires" END,
                 "updatedAt"     = now()
               WHERE id = $1
               RETURNING {SELECT_COLS}"#
        )))
        .bind(id)
        .bind(input.name)
        .bind(input.email)
        .bind(input.email_verified)
        .bind(image_set)
        .bind(image_val)
        .bind(role_set)
        .bind(role_val)
        .bind(banned_set)
        .bind(banned_val)
        .bind(ban_reason_set)
        .bind(ban_reason_val)
        .bind(ban_expires_set)
        .bind(ban_expires_val)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let result = sqlx::query(r#"DELETE FROM "user" WHERE id = $1"#)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}
