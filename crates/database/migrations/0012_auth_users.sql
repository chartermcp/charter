-- Read-only projection of signed-up accounts for /v1 relations and includes.
-- Resource name `auth_users` maps here; sign-up still writes metadata_users.
-- jsonb_build_object keeps the view non-updatable (no INSTEAD OF triggers).
CREATE OR REPLACE VIEW auth_users AS
SELECT
    id,
    created_at,
    updated_at,
    NULL::timestamptz AS deleted_at,
    jsonb_build_object(
        'name', name,
        'email', email
    ) AS data
FROM metadata_users;
