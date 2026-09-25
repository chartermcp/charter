-- No foreign keys, so this can be created in any order relative to the
-- registry tables.
CREATE TABLE IF NOT EXISTS metadata_webhooks (
    id             TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    name           TEXT NOT NULL UNIQUE,
    url            TEXT NOT NULL,
    event_pattern  TEXT NOT NULL,
    enabled        INTEGER NOT NULL DEFAULT 1,
    headers        TEXT,
    retry_config   TEXT,
    field_ids      TEXT,
    secret         TEXT,
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX IF NOT EXISTS metadata_idx_webhooks_enabled ON metadata_webhooks (enabled);
