//! Schema setup for the auth tables.
//!
//! Two separate sets: `users` / `sessions` / `accounts` / `service_accounts` /
//! `api_keys` for the people using the API, and `admins` / `admin_identities`
//! for the operators running Charter. Keeping them apart is what stops an end
//! user reaching the registry by editing their own record.
//!
//! Columns are `snake_case` here; the `camelCase` wire shape comes from serde.

use sqlx::PgPool;

use crate::Result;

/// Tables Charter used to create and no longer does. Dropped on teardown so a
/// reset doesn't strand them. Children first, since two of them reference
/// `oauth_applications`.
const LEGACY_TABLES: &[&str] = &[
    "DROP TABLE IF EXISTS invitations CASCADE",
    "DROP TABLE IF EXISTS oauth_consents CASCADE",
    "DROP TABLE IF EXISTS oauth_access_tokens CASCADE",
    "DROP TABLE IF EXISTS oauth_applications CASCADE",
    "DROP TABLE IF EXISTS verifications CASCADE",
];

/// Create every auth table and index, in one transaction. Safe to re-run.
pub(crate) async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_users (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name            text NOT NULL,
            email           text NOT NULL,
            email_verified  boolean NOT NULL DEFAULT false,
            image           text,
            created_at      timestamptz NOT NULL DEFAULT now(),
            updated_at      timestamptz NOT NULL DEFAULT now(),
            role            text,
            banned          boolean DEFAULT false,
            ban_reason      text,
            ban_expires     timestamptz
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_sessions (
            id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            expires_at       timestamptz NOT NULL,
            token            text NOT NULL,
            created_at       timestamptz NOT NULL DEFAULT now(),
            updated_at       timestamptz NOT NULL DEFAULT now(),
            ip_address       text,
            user_agent       text,
            user_id          uuid NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
            impersonated_by  text
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_accounts (
            id                          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            account_id                  text NOT NULL,
            provider_id                 text NOT NULL,
            user_id                     uuid NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
            access_token                text,
            refresh_token               text,
            id_token                    text,
            access_token_expires_at     timestamptz,
            refresh_token_expires_at    timestamptz,
            scope                       text,
            password                    text,
            created_at                  timestamptz NOT NULL DEFAULT now(),
            updated_at                  timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    // Control-plane operators. Kept out of `users` so that nothing an end user
    // can do to their own record reaches this table.
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_admins (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name           text NOT NULL,
            email          text NOT NULL,
            disabled       boolean NOT NULL DEFAULT false,
            password_hash  text,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    // Which external login maps to which admin, filled in on first sign-in.
    // Its own table so an admin can later have more than one, the same way
    // `accounts` works for users.
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_admin_identities (
            id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            admin_id   uuid NOT NULL REFERENCES metadata_admins(id) ON DELETE CASCADE,
            issuer     text NOT NULL,
            subject    text NOT NULL,
            email      text NOT NULL,
            linked_at  timestamptz NOT NULL DEFAULT now(),
            UNIQUE (issuer, subject)
        )",
    )
    .execute(&mut *tx)
    .await?;

    // Machine identities that own API keys the way a person does, so a key
    // doesn't die when whoever created it leaves. `role` has no default —
    // giving a machine access should be a deliberate choice.
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_service_accounts (
            id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name         text NOT NULL,
            description  text,
            role         text NOT NULL,
            disabled     boolean NOT NULL DEFAULT false,
            created_by   uuid REFERENCES metadata_admins(id) ON DELETE SET NULL,
            created_at   timestamptz NOT NULL DEFAULT now(),
            updated_at   timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    // Exactly one of `user_id` / `service_account_id` is set, enforced by the
    // database, so a key is never ownerless or owned twice. Both keep a real
    // foreign key, so deleting an owner takes its keys with it.
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_api_keys (
            id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name                text,
            token_prefix        text NOT NULL,
            token_hash          text NOT NULL,
            user_id             uuid REFERENCES metadata_users(id) ON DELETE CASCADE,
            service_account_id  uuid REFERENCES metadata_service_accounts(id) ON DELETE CASCADE,
            enabled             boolean NOT NULL DEFAULT true,
            expires_at          timestamptz,
            last_request        timestamptz,
            request_count       bigint NOT NULL DEFAULT 0,
            created_at          timestamptz NOT NULL DEFAULT now(),
            updated_at          timestamptz NOT NULL DEFAULT now(),
            CONSTRAINT metadata_api_keys_exactly_one_owner
                CHECK (num_nonnulls(user_id, service_account_id) = 1)
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_token_throttles (
            id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            scope         text NOT NULL,
            ip            text NOT NULL,
            count         integer NOT NULL,
            window_start  timestamptz NOT NULL,
            updated_at    timestamptz NOT NULL DEFAULT now(),
            UNIQUE (scope, ip)
        )",
    )
    .execute(&mut *tx)
    .await?;

    for sql in [
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_users_email ON metadata_users (email)",
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_sessions_token ON metadata_sessions (token)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_sessions_user_id ON metadata_sessions (user_id)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_accounts_user_id ON metadata_accounts (user_id)",
        // Was a plain index: two concurrent OAuth callbacks for the same
        // external identity could both pass a check-then-insert and create
        // duplicate rows. Renamed rather than reusing the old name — `CREATE
        // UNIQUE INDEX IF NOT EXISTS idx_accounts_provider` would silently
        // no-op against a database that already has the non-unique index
        // under that name.
        "DROP INDEX IF EXISTS idx_accounts_provider",
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_uq_accounts_provider_account ON metadata_accounts (provider_id, account_id)",
        // Case-insensitive, so `Jane@Corp.com` finds the row created as
        // `jane@corp.com` instead of quietly making a second admin.
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_admins_email ON metadata_admins (lower(email))",
        "CREATE INDEX IF NOT EXISTS metadata_idx_admin_identities_admin_id ON metadata_admin_identities (admin_id)",
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_service_accounts_name ON metadata_service_accounts (name)",
        // Unique: this is looked up on every authenticated request, and two
        // rows sharing a hash would make the answer arbitrary.
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_api_keys_token_hash ON metadata_api_keys (token_hash)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_api_keys_user_id ON metadata_api_keys (user_id)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_api_keys_service_account_id ON metadata_api_keys (service_account_id)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Drop every auth table, children first. Used by tests and
/// `charter migrate --reset`.
///
/// Clears [`LEGACY_TABLES`] too, since nothing else names them any more.
pub(crate) async fn drop_schema(pool: &PgPool) -> Result<()> {
    for sql in LEGACY_TABLES {
        sqlx::query(*sql).execute(pool).await?;
    }

    for sql in [
        "DROP TABLE IF EXISTS metadata_token_throttles CASCADE",
        "DROP TABLE IF EXISTS metadata_api_keys CASCADE",
        "DROP TABLE IF EXISTS metadata_service_accounts CASCADE",
        "DROP TABLE IF EXISTS metadata_admin_identities CASCADE",
        "DROP TABLE IF EXISTS metadata_admins CASCADE",
        "DROP TABLE IF EXISTS metadata_accounts CASCADE",
        "DROP TABLE IF EXISTS metadata_sessions CASCADE",
        "DROP TABLE IF EXISTS metadata_users CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
