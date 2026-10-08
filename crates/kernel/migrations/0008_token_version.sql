-- Access-token version for PASETO `tv` checks. Bumped on ban, role change,
-- password change, and sign-out-all so outstanding access tokens fail closed
-- without a separate auth round-trip.
ALTER TABLE metadata_users
    ADD COLUMN IF NOT EXISTS token_version integer NOT NULL DEFAULT 0;
