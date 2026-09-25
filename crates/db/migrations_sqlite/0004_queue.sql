CREATE TABLE IF NOT EXISTS metadata_queue_job_batches (
    id                TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    name              TEXT NOT NULL,
    total_jobs        INTEGER NOT NULL,
    pending_jobs      INTEGER NOT NULL,
    failed_jobs       INTEGER NOT NULL DEFAULT 0,
    failed_job_ids    TEXT NOT NULL DEFAULT '[]',
    options           TEXT NOT NULL DEFAULT '{}',
    cancelled_at      TEXT,
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    finished_at       TEXT
);

-- batch_id is on CREATE (SQLite path is always fresh; no ALTER ADD COLUMN).
CREATE TABLE IF NOT EXISTS metadata_queue_jobs (
    id              TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    queue           TEXT NOT NULL DEFAULT 'default',
    job_type        TEXT NOT NULL,
    payload         TEXT NOT NULL DEFAULT '{}',
    attempts        INTEGER NOT NULL DEFAULT 0,
    max_attempts    INTEGER NOT NULL DEFAULT 3,
    available_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    reserved_until  TEXT,
    reserved_by     TEXT,
    last_error      TEXT,
    batch_id        TEXT REFERENCES metadata_queue_job_batches(id) ON DELETE SET NULL,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS metadata_queue_failed_jobs (
    id            TEXT PRIMARY KEY NOT NULL,
    queue         TEXT NOT NULL,
    job_type      TEXT NOT NULL,
    payload       TEXT NOT NULL,
    attempts      INTEGER NOT NULL,
    last_error    TEXT NOT NULL,
    failed_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

-- created_by FK and UNIQUE (import_id, row_index) are declared here: SQLite
-- cannot ALTER ADD CONSTRAINT, so 0006 only keeps the orphan cleanup.
CREATE TABLE IF NOT EXISTS metadata_csv_imports (
    id              TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    resource_id     TEXT NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
    batch_id        TEXT REFERENCES metadata_queue_job_batches(id) ON DELETE SET NULL,
    created_by      TEXT REFERENCES metadata_users(id) ON DELETE SET NULL,
    total_rows      INTEGER NOT NULL,
    status          TEXT NOT NULL DEFAULT 'pending',
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    finished_at     TEXT
);

CREATE TABLE IF NOT EXISTS metadata_csv_import_rows (
    id                  TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    import_id           TEXT NOT NULL REFERENCES metadata_csv_imports(id) ON DELETE CASCADE,
    row_index           INTEGER NOT NULL,
    payload             TEXT NOT NULL,
    status              TEXT NOT NULL DEFAULT 'pending',
    error               TEXT,
    inserted_record_id  TEXT,
    created_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE (import_id, row_index)
);

-- The partial index on (queue, available_at) WHERE reserved_until IS NULL is
-- what makes the claim lookup cheap (0007 replaces it with a non-partial index).
CREATE INDEX IF NOT EXISTS metadata_idx_queue_jobs_claim
    ON metadata_queue_jobs (queue, available_at)
    WHERE reserved_until IS NULL;
CREATE INDEX IF NOT EXISTS metadata_idx_queue_jobs_batch
    ON metadata_queue_jobs (batch_id)
    WHERE batch_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS metadata_idx_queue_failed_jobs_queue
    ON metadata_queue_failed_jobs (queue, failed_at DESC);
CREATE INDEX IF NOT EXISTS metadata_idx_queue_job_batches_unfinished
    ON metadata_queue_job_batches (created_at DESC)
    WHERE finished_at IS NULL;
CREATE INDEX IF NOT EXISTS metadata_idx_csv_import_rows_import
    ON metadata_csv_import_rows (import_id, status);
CREATE INDEX IF NOT EXISTS metadata_idx_csv_imports_resource
    ON metadata_csv_imports (resource_id, created_at DESC);
