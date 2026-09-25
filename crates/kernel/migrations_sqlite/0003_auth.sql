-- One identity model: every API key belongs to a metadata_users row, and an
-- operator is a user with admin_since set. A user with no metadata_accounts
-- credential row cannot sign in, which is what a machine identity is.
CREATE TABLE IF NOT EXISTS metadata_users (
    id              TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    name            TEXT NOT NULL,
    email           TEXT NOT NULL,
    email_verified  INTEGER NOT NULL DEFAULT 0,
    image           TEXT,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    role            TEXT,
    banned          INTEGER DEFAULT 0,
    ban_reason      TEXT,
    ban_expires     TEXT,
    admin_since     TEXT
);

CREATE TABLE IF NOT EXISTS metadata_sessions (
    id               TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    expires_at       TEXT NOT NULL,
    token            TEXT NOT NULL,
    created_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    ip_address       TEXT,
    user_agent       TEXT,
    user_id          TEXT NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
    impersonated_by  TEXT
);

CREATE TABLE IF NOT EXISTS metadata_accounts (
    id                          TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    account_id                  TEXT NOT NULL,
    provider_id                 TEXT NOT NULL,
    user_id                     TEXT NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
    access_token                TEXT,
    refresh_token               TEXT,
    id_token                    TEXT,
    access_token_expires_at     TEXT,
    refresh_token_expires_at    TEXT,
    scope                       TEXT,
    password                    TEXT,
    created_at                  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at                  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

-- user_id is NOT NULL with a real foreign key, so a key is never ownerless
-- and deleting its owner takes it along.
CREATE TABLE IF NOT EXISTS metadata_api_keys (
    id             TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    name           TEXT,
    token_prefix   TEXT NOT NULL,
    token_hash     TEXT NOT NULL,
    user_id        TEXT NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
    enabled        INTEGER NOT NULL DEFAULT 1,
    expires_at     TEXT,
    last_request   TEXT,
    request_count  INTEGER NOT NULL DEFAULT 0,
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS metadata_token_throttles (
    id            TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    scope         TEXT NOT NULL,
    ip            TEXT NOT NULL,
    count         INTEGER NOT NULL,
    window_start  TEXT NOT NULL,
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE (scope, ip)
);

CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_users_email ON metadata_users (email);
CREATE INDEX IF NOT EXISTS metadata_idx_users_admin_since ON metadata_users (admin_since) WHERE admin_since IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_sessions_token ON metadata_sessions (token);
CREATE INDEX IF NOT EXISTS metadata_idx_sessions_user_id ON metadata_sessions (user_id);
CREATE INDEX IF NOT EXISTS metadata_idx_accounts_user_id ON metadata_accounts (user_id);

-- Was a plain index: two concurrent OAuth callbacks for the same external
-- identity could both pass a check-then-insert and create duplicate rows.
-- Renamed rather than reusing the old name -- CREATE UNIQUE INDEX IF NOT
-- EXISTS idx_accounts_provider would silently no-op against a database that
-- already has the non-unique index under that name.
DROP INDEX IF EXISTS idx_accounts_provider;
CREATE UNIQUE INDEX IF NOT EXISTS metadata_uq_accounts_provider_account ON metadata_accounts (provider_id, account_id);

-- Unique: this is looked up on every authenticated request, and two rows
-- sharing a hash would make the answer arbitrary.
CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_api_keys_token_hash ON metadata_api_keys (token_hash);
CREATE INDEX IF NOT EXISTS metadata_idx_api_keys_user_id ON metadata_api_keys (user_id);
