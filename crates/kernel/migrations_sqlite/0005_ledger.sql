-- Append-only: records are inserted and never updated or deleted. No foreign
-- keys -- audit records outlive the entities they describe.
CREATE TABLE IF NOT EXISTS metadata_ledger (
    id              TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    action          TEXT NOT NULL,
    subject         TEXT,
    object          TEXT,
    scope           TEXT,
    data            TEXT NOT NULL DEFAULT '{}',
    context         TEXT NOT NULL DEFAULT '{}',
    idempotency_key TEXT UNIQUE,
    at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX IF NOT EXISTS metadata_idx_ledger_action_at ON metadata_ledger (action, at DESC);
CREATE INDEX IF NOT EXISTS metadata_idx_ledger_at ON metadata_ledger (at DESC);
-- PG GIN on scope omitted; SQLite has no GIN equivalent worth mirroring here.
