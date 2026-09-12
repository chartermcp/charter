-- No foreign keys, so this can be created in any order relative to the
-- registry tables.
CREATE TABLE IF NOT EXISTS metadata_webhooks (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name           text NOT NULL UNIQUE,
    url            text NOT NULL,
    event_pattern  text NOT NULL,
    enabled        boolean NOT NULL DEFAULT true,
    headers        jsonb,
    retry_config   jsonb,
    field_ids      jsonb,
    secret         text,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS metadata_idx_webhooks_enabled ON metadata_webhooks (enabled);
