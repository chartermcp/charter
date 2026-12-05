CREATE TABLE IF NOT EXISTS metadata_resources (
    id                     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name                   text NOT NULL UNIQUE,
    description            text,
    enabled                boolean NOT NULL DEFAULT true,
    read_only              boolean NOT NULL DEFAULT false,
    allow_anonymous_access boolean NOT NULL DEFAULT false,
    created_at             timestamptz NOT NULL DEFAULT now(),
    updated_at             timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS metadata_permissions (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    resource_id  uuid NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
    role         text NOT NULL,
    action       text NOT NULL,
    fields       jsonb NOT NULL DEFAULT '[]'::jsonb,
    filters      jsonb,
    checks       jsonb,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (resource_id, role, action)
);

CREATE TABLE IF NOT EXISTS metadata_fields (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name         text NOT NULL UNIQUE,
    field_type   text NOT NULL,
    display_name text,
    description  text,
    content_type text,
    enum_values  jsonb,
    relations    jsonb,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS metadata_resource_fields (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    resource_id    uuid NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
    field_id       uuid NOT NULL REFERENCES metadata_fields(id) ON DELETE RESTRICT,
    required       boolean NOT NULL DEFAULT false,
    sortable       boolean NOT NULL DEFAULT false,
    searchable     boolean NOT NULL DEFAULT false,
    is_unique      boolean NOT NULL DEFAULT false,
    default_value  jsonb,
    validations    jsonb,
    generated_from jsonb,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (resource_id, field_id)
);

CREATE INDEX IF NOT EXISTS metadata_idx_permissions_resource_id ON metadata_permissions (resource_id);
CREATE INDEX IF NOT EXISTS metadata_idx_permissions_role ON metadata_permissions (role);
CREATE INDEX IF NOT EXISTS metadata_idx_permissions_lookup ON metadata_permissions (resource_id, role, action);
CREATE INDEX IF NOT EXISTS metadata_idx_resource_fields_resource_id ON metadata_resource_fields (resource_id);
CREATE INDEX IF NOT EXISTS metadata_idx_resource_fields_field_id ON metadata_resource_fields (field_id);
