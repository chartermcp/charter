use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt, Result};

/// One credential row per (provider, externalAccountId). Better Auth uses
/// `provider_id = "credential"` for password rows; OAuth providers use their
/// provider id (e.g. `"google"`, `"github"`).
///
/// Serializes as Better-Auth's camelCase wire format but deserializes from the
/// port's `snake_case` `to_jsonb(row)` projection via `#[serde(alias = ...)]`
/// on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRow {
    pub id: Uuid,
    #[serde(rename = "accountId", alias = "account_id")]
    pub account_id: String,
    #[serde(rename = "providerId", alias = "provider_id")]
    pub provider_id: String,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Uuid,
    #[serde(rename = "accessToken", alias = "access_token")]
    pub access_token: Option<String>,
    #[serde(rename = "refreshToken", alias = "refresh_token")]
    pub refresh_token: Option<String>,
    #[serde(rename = "idToken", alias = "id_token")]
    pub id_token: Option<String>,
    #[serde(rename = "accessTokenExpiresAt", alias = "access_token_expires_at")]
    pub access_token_expires_at: Option<DateTime<Utc>>,
    #[serde(rename = "refreshTokenExpiresAt", alias = "refresh_token_expires_at")]
    pub refresh_token_expires_at: Option<DateTime<Utc>>,
    pub scope: Option<String>,
    pub password: Option<String>,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
}

/// Insert input for [`Accounts::create`].
#[derive(Debug, Clone)]
pub struct CreateAccount {
    pub user_id: Uuid,
    pub account_id: String,
    pub provider_id: String,
    pub password: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub access_token_expires_at: Option<DateTime<Utc>>,
    pub refresh_token_expires_at: Option<DateTime<Utc>>,
    pub scope: Option<String>,
}

/// Query builder over the `accounts` table.
#[derive(Clone)]
pub struct Accounts {
    db: Arc<dyn Database>,
}

impl Accounts {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    /// Find a single (provider, accountId) row. `account_id` is the user's
    /// identifier within the provider.
    pub async fn find_by_provider(
        &self,
        provider_id: &str,
        account_id: &str,
    ) -> Result<Option<AccountRow>> {
        let rows = self
            .db
            .query_as::<AccountRow>(
                "SELECT to_jsonb(a) FROM metadata_accounts a \
                 WHERE a.provider_id = $1 AND a.account_id = $2",
                &[json!(provider_id), json!(account_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// All credentials a user has linked.
    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<AccountRow>> {
        let rows = self
            .db
            .query_as::<AccountRow>(
                "SELECT to_jsonb(a) FROM metadata_accounts a \
                 WHERE a.user_id = $1::uuid ORDER BY a.created_at",
                &[json!(user_id)],
            )
            .await?;
        Ok(rows)
    }

    /// Find the user's password row (the `"credential"` provider).
    pub async fn find_credential(&self, user_id: Uuid) -> Result<Option<AccountRow>> {
        let rows = self
            .db
            .query_as::<AccountRow>(
                "SELECT to_jsonb(a) FROM metadata_accounts a \
                 WHERE a.user_id = $1::uuid AND a.provider_id = 'credential'",
                &[json!(user_id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    /// Insert a new (provider, accountId) row. If a concurrent call already
    /// won the race for the same identity, resolves against
    /// `uq_accounts_provider_account` instead of erroring: the cached OAuth
    /// tokens are refreshed to this call's (equally current) values, but
    /// `user_id` and `password` are left alone so a race can never reassign
    /// an existing credential to a different owner.
    pub async fn create(&self, input: CreateAccount) -> Result<AccountRow> {
        let id = Uuid::new_v4();
        let rows = self
            .db
            .query_as::<AccountRow>(
                "WITH upserted AS (
                     INSERT INTO metadata_accounts
                         (id, account_id, provider_id, user_id, password,
                          access_token, refresh_token, id_token,
                          access_token_expires_at, refresh_token_expires_at, scope)
                     VALUES ($1::uuid, $2, $3, $4::uuid, $5, $6, $7, $8,
                             $9::timestamptz, $10::timestamptz, $11)
                     ON CONFLICT (provider_id, account_id) DO UPDATE SET
                         access_token             = EXCLUDED.access_token,
                         refresh_token            = EXCLUDED.refresh_token,
                         id_token                 = EXCLUDED.id_token,
                         access_token_expires_at  = EXCLUDED.access_token_expires_at,
                         refresh_token_expires_at = EXCLUDED.refresh_token_expires_at,
                         scope                    = EXCLUDED.scope,
                         updated_at               = now()
                     RETURNING *
                 )
                 SELECT to_jsonb(upserted) FROM upserted",
                &[
                    json!(id),
                    json!(input.account_id),
                    json!(input.provider_id),
                    json!(input.user_id),
                    json!(input.password),
                    json!(input.access_token),
                    json!(input.refresh_token),
                    json!(input.id_token),
                    json!(input.access_token_expires_at),
                    json!(input.refresh_token_expires_at),
                    json!(input.scope),
                ],
            )
            .await?;

        rows.into_iter().next().ok_or_else(|| {
            DatabaseError::Internal(
                "INSERT ... ON CONFLICT ... RETURNING produced no row".to_owned(),
            )
            .into()
        })
    }

    /// Replace the password hash on a "credential" account, bumping `updated_at`.
    pub async fn update_password(&self, user_id: Uuid, new_hash: &str) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_accounts SET password = $2, updated_at = now()
                 WHERE user_id = $1::uuid AND provider_id = 'credential'
                 RETURNING to_jsonb(id)",
                &[json!(user_id), json!(new_hash)],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    /// Replace cached OAuth tokens (typically after a refresh).
    #[expect(clippy::too_many_arguments)] // OAuth token bundle; struct wrapper adds no clarity at the single call site
    pub async fn update_tokens(
        &self,
        id: Uuid,
        access_token: Option<&str>,
        refresh_token: Option<&str>,
        id_token: Option<&str>,
        access_token_expires_at: Option<DateTime<Utc>>,
        refresh_token_expires_at: Option<DateTime<Utc>>,
    ) -> Result<bool> {
        let updated = self
            .db
            .execute(
                "UPDATE metadata_accounts SET
                     access_token             = $2,
                     refresh_token            = $3,
                     id_token                 = $4,
                     access_token_expires_at  = $5::timestamptz,
                     refresh_token_expires_at = $6::timestamptz,
                     updated_at               = now()
                 WHERE id = $1::uuid
                 RETURNING to_jsonb(id)",
                &[
                    json!(id),
                    json!(access_token),
                    json!(refresh_token),
                    json!(id_token),
                    json!(access_token_expires_at),
                    json!(refresh_token_expires_at),
                ],
            )
            .await?;
        Ok(!updated.is_empty())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_accounts WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }
}
