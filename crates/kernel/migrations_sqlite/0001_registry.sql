CREATE TABLE IF NOT EXISTS metadata_resources (
    id                     TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    name                   TEXT NOT NULL UNIQUE,
    description            TEXT,
    enabled                INTEGER NOT NULL DEFAULT 1,
    read_only              INTEGER NOT NULL DEFAULT 0,
    allow_anonymous_access INTEGER NOT NULL DEFAULT 0,
    created_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS metadata_permissions (
    id           TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    resource_id  TEXT NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
    role         TEXT NOT NULL,
    action       TEXT NOT NULL,
    fields       TEXT NOT NULL DEFAULT '[]',
    filters      TEXT,
    checks       TEXT,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE (resource_id, role, action)
);

CREATE TABLE IF NOT EXISTS metadata_fields (
    id           TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    name         TEXT NOT NULL UNIQUE,
    field_type   TEXT NOT NULL,
    display_name TEXT,
    description  TEXT,
    content_type TEXT,
    enum_values  TEXT,
    relations    TEXT,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE IF NOT EXISTS metadata_resource_fields (
    id             TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(6)))),
    resource_id    TEXT NOT NULL REFERENCES metadata_resources(id) ON DELETE CASCADE,
    field_id       TEXT NOT NULL REFERENCES metadata_fields(id) ON DELETE RESTRICT,
    required       INTEGER NOT NULL DEFAULT 0,
    sortable       INTEGER NOT NULL DEFAULT 0,
    searchable     INTEGER NOT NULL DEFAULT 0,
    is_unique      INTEGER NOT NULL DEFAULT 0,
    default_value  TEXT,
    validations    TEXT,
    generated_from TEXT,
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE (resource_id, field_id)
);

CREATE INDEX IF NOT EXISTS metadata_idx_permissions_resource_id ON metadata_permissions (resource_id);
CREATE INDEX IF NOT EXISTS metadata_idx_permissions_role ON metadata_permissions (role);
CREATE INDEX IF NOT EXISTS metadata_idx_permissions_lookup ON metadata_permissions (resource_id, role, action);
CREATE INDEX IF NOT EXISTS metadata_idx_resource_fields_resource_id ON metadata_resource_fields (resource_id);
CREATE INDEX IF NOT EXISTS metadata_idx_resource_fields_field_id ON metadata_resource_fields (field_id);
