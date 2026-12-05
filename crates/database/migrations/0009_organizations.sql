-- Platform organizations (Pro): membership, invitations, and org-scoped SSO.
CREATE TABLE IF NOT EXISTS metadata_organizations (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name        text NOT NULL,
    slug        text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_organizations_slug
    ON metadata_organizations (slug);

CREATE TABLE IF NOT EXISTS metadata_organization_members (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id      uuid NOT NULL REFERENCES metadata_organizations(id) ON DELETE CASCADE,
    user_id     uuid NOT NULL REFERENCES metadata_users(id) ON DELETE CASCADE,
    org_role    text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, user_id)
);

CREATE INDEX IF NOT EXISTS metadata_idx_organization_members_user
    ON metadata_organization_members (user_id);

CREATE TABLE IF NOT EXISTS metadata_invitations (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id       uuid NOT NULL REFERENCES metadata_organizations(id) ON DELETE CASCADE,
    email        text NOT NULL,
    org_role     text NOT NULL,
    token_hash   text NOT NULL,
    invited_by   uuid REFERENCES metadata_users(id) ON DELETE SET NULL,
    expires_at   timestamptz NOT NULL,
    accepted_at  timestamptz,
    revoked_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS metadata_idx_invitations_token_hash
    ON metadata_invitations (token_hash);

CREATE INDEX IF NOT EXISTS metadata_idx_invitations_org
    ON metadata_invitations (org_id);

CREATE TABLE IF NOT EXISTS metadata_sso_providers (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id          uuid NOT NULL REFERENCES metadata_organizations(id) ON DELETE CASCADE,
    issuer          text NOT NULL,
    client_id       text NOT NULL,
    client_secret   text NOT NULL,
    domains         text[] NOT NULL DEFAULT '{}',
    enabled         boolean NOT NULL DEFAULT false,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id)
);

CREATE INDEX IF NOT EXISTS metadata_idx_sso_providers_org
    ON metadata_sso_providers (org_id);
