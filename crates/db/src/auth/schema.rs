//! Schema setup for Better-Auth-compatible tables.
//!
//! Tables and columns match Better Auth's defaults column-for-column so that an
//! existing Better-Auth-bootstrapped Postgres can be picked up by snaapi without
//! data migration. Better Auth (with its pg/Kysely adapter) emits camelCase
//! table and column identifiers; we preserve that by quoting them everywhere.
//!
//! Source of truth references (under
//! `/Users/jason/go/src/github.com/snaapi/snaapi/node_modules/`):
//! - `@better-auth/core/dist/db/get-tables.mjs` — user, session, account, verification
//! - `@better-auth/api-key/dist/index.mjs` (`apiKeySchema`) — apikey
//! - `better-auth/dist/plugins/admin/schema.mjs` — admin extensions on user + session
//! - `better-auth/dist/plugins/oidc-provider/schema.mjs` — oauthApplication, oauthAccessToken, oauthConsent
//! - `snaapi/src/betterauth/plugins/mcpAudience/mod.ts` — adds `audience` to oauthAccessToken
//! - `snaapi/src/betterauth/plugins/userInvitations/mod.ts` — `_userInvitations`

use sqlx::PgPool;

use crate::Result;

/// Create every Better-Auth-compatible table (and the custom `_userInvitations`
/// table) plus their indexes, idempotently. Wrapped in a single transaction.

#[allow(clippy::too_many_lines)] // sequence of CREATE TABLE/INDEX blocks; splitting just shuffles SQL
pub(crate) async fn ensure_schema(pool: &PgPool) -> Result<()> {
    let mut tx = pool.begin().await?;

    // ---- user (core + admin plugin extensions) -----------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "user" (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name            text NOT NULL,
            email           text NOT NULL,
            "emailVerified" boolean NOT NULL DEFAULT false,
            image           text,
            "createdAt"     timestamptz NOT NULL DEFAULT now(),
            "updatedAt"     timestamptz NOT NULL DEFAULT now(),
            role            text,
            banned          boolean DEFAULT false,
            "banReason"     text,
            "banExpires"    timestamptz
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- session (core + admin extension) ----------------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS session (
            id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            "expiresAt"      timestamptz NOT NULL,
            token            text NOT NULL,
            "createdAt"      timestamptz NOT NULL DEFAULT now(),
            "updatedAt"      timestamptz NOT NULL DEFAULT now(),
            "ipAddress"      text,
            "userAgent"      text,
            "userId"         uuid NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
            "impersonatedBy" text
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- account -----------------------------------------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS account (
            id                       uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            "accountId"              text NOT NULL,
            "providerId"             text NOT NULL,
            "userId"                 uuid NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
            "accessToken"            text,
            "refreshToken"           text,
            "idToken"                text,
            "accessTokenExpiresAt"   timestamptz,
            "refreshTokenExpiresAt"  timestamptz,
            scope                    text,
            password                 text,
            "createdAt"              timestamptz NOT NULL DEFAULT now(),
            "updatedAt"              timestamptz NOT NULL DEFAULT now()
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- verification ------------------------------------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS verification (
            id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            identifier  text NOT NULL,
            value       text NOT NULL,
            "expiresAt" timestamptz NOT NULL,
            "createdAt" timestamptz NOT NULL DEFAULT now(),
            "updatedAt" timestamptz NOT NULL DEFAULT now()
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- apikey (api-key plugin) -------------------------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS apikey (
            id                    uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            "configId"            text NOT NULL DEFAULT 'default',
            name                  text,
            start                 text,
            "referenceId"         uuid NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
            prefix                text,
            key                   text NOT NULL,
            "refillInterval"      bigint,
            "refillAmount"        integer,
            "lastRefillAt"        timestamptz,
            enabled               boolean DEFAULT true,
            "rateLimitEnabled"    boolean DEFAULT true,
            "rateLimitTimeWindow" bigint,
            "rateLimitMax"        integer,
            "requestCount"        bigint NOT NULL DEFAULT 0,
            remaining             integer,
            "lastRequest"         timestamptz,
            "expiresAt"           timestamptz,
            "createdAt"           timestamptz NOT NULL DEFAULT now(),
            "updatedAt"           timestamptz NOT NULL DEFAULT now(),
            permissions           text,
            metadata              text
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- oauthApplication (oidc-provider) ----------------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "oauthApplication" (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            name           text NOT NULL,
            icon           text,
            metadata       text,
            "clientId"     text NOT NULL UNIQUE,
            "clientSecret" text,
            "redirectUrls" text NOT NULL,
            type           text NOT NULL,
            disabled       boolean DEFAULT false,
            "userId"       uuid REFERENCES "user"(id) ON DELETE CASCADE,
            "createdAt"    timestamptz NOT NULL DEFAULT now(),
            "updatedAt"    timestamptz NOT NULL DEFAULT now()
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- oauthAccessToken (oidc-provider + mcpAudience extension) ----------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "oauthAccessToken" (
            id                       uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            "accessToken"            text NOT NULL UNIQUE,
            "refreshToken"           text NOT NULL UNIQUE,
            "accessTokenExpiresAt"   timestamptz NOT NULL,
            "refreshTokenExpiresAt"  timestamptz NOT NULL,
            "clientId"               text NOT NULL REFERENCES "oauthApplication"("clientId") ON DELETE CASCADE,
            "userId"                 uuid REFERENCES "user"(id) ON DELETE CASCADE,
            scopes                   text NOT NULL,
            "createdAt"              timestamptz NOT NULL DEFAULT now(),
            "updatedAt"              timestamptz NOT NULL DEFAULT now(),
            audience                 text
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- oauthConsent (oidc-provider) --------------------------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "oauthConsent" (
            id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            "clientId"     text NOT NULL REFERENCES "oauthApplication"("clientId") ON DELETE CASCADE,
            "userId"       uuid NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
            scopes         text NOT NULL,
            "createdAt"    timestamptz NOT NULL DEFAULT now(),
            "updatedAt"    timestamptz NOT NULL DEFAULT now(),
            "consentGiven" boolean NOT NULL
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- _userInvitations (custom userInvitations plugin) ------------------
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "_userInvitations" (
            id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            email         text NOT NULL,
            name          text NOT NULL,
            role          text,
            data          text,
            "tokenHash"   text NOT NULL,
            status        text NOT NULL DEFAULT 'pending',
            "expiresAt"   timestamptz NOT NULL,
            "acceptedAt"  timestamptz,
            "invitedById" uuid REFERENCES "user"(id) ON DELETE SET NULL,
            "createdAt"   timestamptz NOT NULL DEFAULT now(),
            "updatedAt"   timestamptz NOT NULL DEFAULT now()
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- _token_throttle (custom registry plugin) --------------------------
    // H-12: brute-force throttle for POST /api/auth/token. Tracks failed
    // attempts per (scope, ip) within a sliding window.
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "_token_throttle" (
            id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            scope         text NOT NULL,
            ip            text NOT NULL,
            count         integer NOT NULL,
            "windowStart" timestamptz NOT NULL,
            "updatedAt"   timestamptz NOT NULL DEFAULT now(),
            UNIQUE (scope, ip)
        )"#,
    )
    .execute(&mut *tx)
    .await?;

    // ---- indexes -----------------------------------------------------------
    for sql in [
        // user: email is unique
        r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_user_email ON "user" (email)"#,
        // session: token unique, userId indexed
        r"CREATE UNIQUE INDEX IF NOT EXISTS idx_session_token ON session (token)",
        r#"CREATE INDEX IF NOT EXISTS idx_session_userId ON session ("userId")"#,
        // account: userId indexed; (providerId, accountId) lookup
        r#"CREATE INDEX IF NOT EXISTS idx_account_userId ON account ("userId")"#,
        r#"CREATE INDEX IF NOT EXISTS idx_account_provider ON account ("providerId", "accountId")"#,
        // verification: identifier lookup
        r"CREATE INDEX IF NOT EXISTS idx_verification_identifier ON verification (identifier)",
        // apikey: key + referenceId + configId
        r"CREATE INDEX IF NOT EXISTS idx_apikey_key ON apikey (key)",
        r#"CREATE INDEX IF NOT EXISTS idx_apikey_referenceId ON apikey ("referenceId")"#,
        r#"CREATE INDEX IF NOT EXISTS idx_apikey_configId ON apikey ("configId")"#,
        // oauthAccessToken: lookup keys
        r#"CREATE INDEX IF NOT EXISTS idx_oauthAccessToken_clientId ON "oauthAccessToken" ("clientId")"#,
        r#"CREATE INDEX IF NOT EXISTS idx_oauthAccessToken_userId ON "oauthAccessToken" ("userId")"#,
        // oauthConsent: composite lookup
        r#"CREATE INDEX IF NOT EXISTS idx_oauthConsent_user_client ON "oauthConsent" ("userId", "clientId")"#,
        // _userInvitations: tokenHash + email
        r#"CREATE UNIQUE INDEX IF NOT EXISTS idx_userInvitations_tokenHash ON "_userInvitations" ("tokenHash")"#,
        r#"CREATE INDEX IF NOT EXISTS idx_userInvitations_email ON "_userInvitations" (email)"#,
    ] {
        sqlx::query(sql).execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Drop every auth table in dependency order. Used by tests.
pub(crate) async fn drop_schema(pool: &PgPool) -> Result<()> {
    for sql in [
        r#"DROP TABLE IF EXISTS "_token_throttle" CASCADE"#,
        r#"DROP TABLE IF EXISTS "_userInvitations" CASCADE"#,
        r#"DROP TABLE IF EXISTS "oauthConsent" CASCADE"#,
        r#"DROP TABLE IF EXISTS "oauthAccessToken" CASCADE"#,
        r#"DROP TABLE IF EXISTS "oauthApplication" CASCADE"#,
        r"DROP TABLE IF EXISTS apikey CASCADE",
        r"DROP TABLE IF EXISTS verification CASCADE",
        r"DROP TABLE IF EXISTS account CASCADE",
        r"DROP TABLE IF EXISTS session CASCADE",
        r#"DROP TABLE IF EXISTS "user" CASCADE"#,
    ] {
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}
