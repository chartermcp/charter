-- Append-only: records are inserted and never updated or deleted. No foreign
-- keys -- audit records outlive the entities they describe.
CREATE TABLE IF NOT EXISTS metadata_ledger (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    action          text NOT NULL,
    subject         jsonb,
    object          jsonb,
    scope           jsonb,
    data            jsonb NOT NULL DEFAULT '{}'::jsonb,
    context         jsonb NOT NULL DEFAULT '{}'::jsonb,
    idempotency_key text UNIQUE,
    at              timestamptz NOT NULL DEFAULT now(),
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS metadata_idx_ledger_action_at ON metadata_ledger (action, at DESC);
CREATE INDEX IF NOT EXISTS metadata_idx_ledger_at ON metadata_ledger (at DESC);
CREATE INDEX IF NOT EXISTS metadata_idx_ledger_scope ON metadata_ledger USING gin (scope);
