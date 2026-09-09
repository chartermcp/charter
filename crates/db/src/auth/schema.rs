//! Schema setup for the auth tables.
//!
//! One identity model: every API key belongs to a `metadata_users` row, and an
//! operator is a user with `admin_since` set. A user with no `metadata_accounts`
//! credential row cannot sign in, which is what a machine identity is.
//!
//! Columns are `snake_case` here; the `camelCase` wire shape comes from serde.

use sqlx::PgPool;

use crate::Result;

/// Tables Charter used to create and no longer does. Dropped on teardown so a
/// reset doesn't strand them. Children first, so each drop finds its parent
/// still present.
const LEGACY_TABLES: &[&str] = &[
    "DROP TABLE IF EXISTS invitations CASCADE",
    "DROP TABLE IF EXISTS oauth_consents CASCADE",
    "DROP TABLE IF EXISTS oauth_access_tokens CASCADE",
    "DROP TABLE IF EXISTS oauth_applications CASCADE",
    "DROP TABLE IF EXISTS verifications CASCADE",
    "DROP TABLE IF EXISTS metadata_admin_identities CASCADE",
    "DROP TABLE IF EXISTS metadata_service_accounts CASCADE",
    "DROP TABLE IF EXISTS metadata_admins CASCADE",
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
            ban_expires     timestamptz,
            admin_since     timestamptz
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

    // `user_id` is NOT NULL with a real foreign key, so a key is never
    // ownerless and deleting its owner takes it along.
    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS metadata_api_keys (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name           text,
            token_prefix   text NOT NULL,
            token_hash     text NOT NULL,
            user_id        uuid NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
            enabled        boolean NOT NULL DEFAULT true,
            expires_at     timestamptz,
            last_request   timestamptz,
            request_count  bigint NOT NULL DEFAULT 0,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now()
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
        "CREATE INDEX IF NOT EXISTS metadata_idx_users_admin_since ON metadata_users (admin_since) WHERE admin_since IS NOT NULL",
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
        // Unique: this is looked up on every authenticated request, and two
        // rows sharing a hash would make the answer arbitrary.
        "CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_api_keys_token_hash ON metadata_api_keys (token_hash)",
        "CREATE INDEX IF NOT EXISTS metadata_idx_api_keys_user_id ON metadata_api_keys (user_id)",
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
        "DROP TABLE IF EXISTS metadata_accounts CASCADE",
        "DROP TABLE IF EXISTS metadata_sessions CASCADE",
        "DROP TABLE IF EXISTS metadata_users CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
