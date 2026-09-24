-- Backs the queue claim: an ordered range scan per queue that already satisfies
-- ORDER BY available_at and stops at LIMIT 1. Not partial on
-- `reserved_until IS NULL`, because the claim's predicate is
-- `reserved_until IS NULL OR reserved_until < now()` and Postgres cannot prove
-- that implies the index predicate. INCLUDE carries reserved_until so the
-- reserved-row check reads no extra column.
DROP INDEX IF EXISTS metadata_idx_queue_jobs_claim;
CREATE INDEX IF NOT EXISTS metadata_idx_queue_jobs_claim
    ON metadata_queue_jobs (queue, available_at) INCLUDE (reserved_until);
