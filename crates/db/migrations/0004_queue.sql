CREATE TABLE IF NOT EXISTS metadata_queue_job_batches (
    id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name              text NOT NULL,
    total_jobs        integer NOT NULL,
    pending_jobs      integer NOT NULL,
    failed_jobs       integer NOT NULL DEFAULT 0,
    failed_job_ids    jsonb NOT NULL DEFAULT '[]'::jsonb,
    options           jsonb NOT NULL DEFAULT '{}'::jsonb,
    cancelled_at      timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    finished_at       timestamptz
);

CREATE TABLE IF NOT EXISTS metadata_queue_jobs (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    queue           text NOT NULL DEFAULT 'default',
    job_type        text NOT NULL,
    payload         jsonb NOT NULL DEFAULT '{}'::jsonb,
    attempts        integer NOT NULL DEFAULT 0,
    max_attempts    integer NOT NULL DEFAULT 3,
    available_at    timestamptz NOT NULL DEFAULT now(),
    reserved_until  timestamptz,
    reserved_by     text,
    last_error      text,
    batch_id        uuid REFERENCES metadata_queue_job_batches(id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);

-- Existing deployments predate the batch_id column; add it idempotently so
-- this migration stays safe to re-run against an already-upgraded database.
ALTER TABLE metadata_queue_jobs
    ADD COLUMN IF NOT EXISTS batch_id uuid
    REFERENCES metadata_queue_job_batches(id) ON DELETE SET NULL;

CREATE TABLE IF NOT EXISTS metadata_queue_failed_jobs (
    id            uuid PRIMARY KEY,
    queue         text NOT NULL,
    job_type      text NOT NULL,
    payload       jsonb NOT NULL,
    attempts      integer NOT NULL,
    last_error    text NOT NULL,
    failed_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS metadata_csv_imports (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    resource_id     uuid NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
    batch_id        uuid REFERENCES metadata_queue_job_batches(id) ON DELETE SET NULL,
    created_by      uuid,
    total_rows      integer NOT NULL,
    status          text NOT NULL DEFAULT 'pending',
    created_at      timestamptz NOT NULL DEFAULT now(),
    finished_at     timestamptz
);

CREATE TABLE IF NOT EXISTS metadata_csv_import_rows (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    import_id           uuid NOT NULL REFERENCES metadata_csv_imports(id) ON DELETE CASCADE,
    row_index           integer NOT NULL,
    payload             jsonb NOT NULL,
    status              text NOT NULL DEFAULT 'pending',
    error               text,
    inserted_record_id  uuid,
    created_at          timestamptz NOT NULL DEFAULT now()
);

-- The partial index on (queue, available_at) WHERE reserved_until IS NULL is
-- what makes the FOR UPDATE SKIP LOCKED claim cheap.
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
