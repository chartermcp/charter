-- Backs the queue claim: an ordered range scan per queue. PG uses INCLUDE
-- (reserved_until); SQLite has no INCLUDE — ordinary (queue, available_at).
DROP INDEX IF EXISTS metadata_idx_queue_jobs_claim;
CREATE INDEX IF NOT EXISTS metadata_idx_queue_jobs_claim
    ON metadata_queue_jobs (queue, available_at);
