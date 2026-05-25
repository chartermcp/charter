//! Schema setup for the auth tables.
//!
//! All identifiers are `snake_case` so no quoting is needed (Better Auth's
//! `camelCase` shape is mirrored at the JSON layer via serde, not at the DB).

use sqlx::PgPool;

use crate::Result;

/// Create every auth table plus their indexes, idempotently. Wrapped in a
/// single transaction.
#[allow(clippy::too_many_lines)] // sequence of CREATE TABLE/INDEX blocks; splitting just shuffles SQL
pub(crate) async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS users (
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
        r"CREATE TABLE IF NOT EXISTS sessions (
            id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            expires_at       timestamptz NOT NULL,
            token            text NOT NULL,
            created_at       timestamptz NOT NULL DEFAULT now(),
            updated_at       timestamptz NOT NULL DEFAULT now(),
            ip_address       text,
            user_agent       text,
            user_id          uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            impersonated_by  text
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS accounts (
            id                          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            account_id                  text NOT NULL,
            provider_id                 text NOT NULL,
            user_id                     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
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

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS verifications (
            id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            identifier   text NOT NULL,
            value        text NOT NULL,
            expires_at   timestamptz NOT NULL,
            created_at   timestamptz NOT NULL DEFAULT now(),
            updated_at   timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS api_keys (
            id                       uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            config_id                text NOT NULL DEFAULT 'default',
            name                     text,
            start                    text,
            reference_id             uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            prefix                   text,
            key                      text NOT NULL,
            refill_interval          bigint,
            refill_amount            integer,
            last_refill_at           timestamptz,
            enabled                  boolean DEFAULT true,
            rate_limit_enabled       boolean DEFAULT true,
            rate_limit_time_window   bigint,
            rate_limit_max           integer,
            request_count            bigint NOT NULL DEFAULT 0,
            remaining                integer,
            last_request             timestamptz,
            expires_at               timestamptz,
            created_at               timestamptz NOT NULL DEFAULT now(),
            updated_at               timestamptz NOT NULL DEFAULT now(),
            permissions              text,
            metadata                 text
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS oauth_applications (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name           text NOT NULL,
            icon           text,
            metadata       text,
            client_id      text NOT NULL UNIQUE,
            client_secret  text,
            redirect_urls  text NOT NULL,
            type           text NOT NULL,
            disabled       boolean DEFAULT false,
            user_id        uuid REFERENCES users(id) ON DELETE CASCADE,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS oauth_access_tokens (
            id                          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            access_token                text NOT NULL UNIQUE,
            refresh_token               text NOT NULL UNIQUE,
            access_token_expires_at     timestamptz NOT NULL,
            refresh_token_expires_at    timestamptz NOT NULL,
            client_id                   text NOT NULL REFERENCES oauth_applications(client_id) ON DELETE CASCADE,
            user_id                     uuid REFERENCES users(id) ON DELETE CASCADE,
            scopes                      text NOT NULL,
            created_at                  timestamptz NOT NULL DEFAULT now(),
            updated_at                  timestamptz NOT NULL DEFAULT now(),
            audience                    text
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS oauth_consents (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            client_id      text NOT NULL REFERENCES oauth_applications(client_id) ON DELETE CASCADE,
            user_id        uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            scopes         text NOT NULL,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now(),
            consent_given  boolean NOT NULL
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS invitations (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            email          text NOT NULL,
            name           text NOT NULL,
            role           text,
            data           text,
            token_hash     text NOT NULL,
            status         text NOT NULL DEFAULT 'pending',
            expires_at     timestamptz NOT NULL,
            accepted_at    timestamptz,
            invited_by_id  uuid REFERENCES users(id) ON DELETE SET NULL,
            created_at     timestamptz NOT NULL DEFAULT now(),
            updated_at     timestamptz NOT NULL DEFAULT now()
        )",
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r"CREATE TABLE IF NOT EXISTS token_throttles (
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
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email ON users (email)",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_sessions_token ON sessions (token)",
        "CREATE INDEX IF NOT EXISTS idx_sessions_user_id ON sessions (user_id)",
        "CREATE INDEX IF NOT EXISTS idx_accounts_user_id ON accounts (user_id)",
        "CREATE INDEX IF NOT EXISTS idx_accounts_provider ON accounts (provider_id, account_id)",
        "CREATE INDEX IF NOT EXISTS idx_verifications_identifier ON verifications (identifier)",
        "CREATE INDEX IF NOT EXISTS idx_api_keys_key ON api_keys (key)",
        "CREATE INDEX IF NOT EXISTS idx_api_keys_reference_id ON api_keys (reference_id)",
        "CREATE INDEX IF NOT EXISTS idx_api_keys_config_id ON api_keys (config_id)",
        "CREATE INDEX IF NOT EXISTS idx_oauth_access_tokens_client_id ON oauth_access_tokens (client_id)",
        "CREATE INDEX IF NOT EXISTS idx_oauth_access_tokens_user_id ON oauth_access_tokens (user_id)",
        "CREATE INDEX IF NOT EXISTS idx_oauth_consents_user_client ON oauth_consents (user_id, client_id)",
        "CREATE UNIQUE INDEX IF NOT EXISTS idxinvitations_token_hash ON invitations (token_hash)",
        "CREATE INDEX IF NOT EXISTS idxinvitations_email ON invitations (email)",
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Drop every auth table in dependency order. Used by tests.
pub(crate) async fn drop_schema(pool: &PgPool) -> Result<()> {
    for sql in [
        "DROP TABLE IF EXISTS token_throttles CASCADE",
        "DROP TABLE IF EXISTS invitations CASCADE",
        "DROP TABLE IF EXISTS oauth_consents CASCADE",
        "DROP TABLE IF EXISTS oauth_access_tokens CASCADE",
        "DROP TABLE IF EXISTS oauth_applications CASCADE",
        "DROP TABLE IF EXISTS api_keys CASCADE",
        "DROP TABLE IF EXISTS verifications CASCADE",
        "DROP TABLE IF EXISTS accounts CASCADE",
        "DROP TABLE IF EXISTS sessions CASCADE",
        "DROP TABLE IF EXISTS users CASCADE",
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
