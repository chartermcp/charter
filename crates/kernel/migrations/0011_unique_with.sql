-- Compound uniqueness siblings for a binding (`uniqueWith` in charter.toml).
-- Empty array means single-field unique (or no uniqueness) as before.
ALTER TABLE metadata_resource_fields
    ADD COLUMN IF NOT EXISTS unique_with jsonb NOT NULL DEFAULT '[]'::jsonb;
