//! The `fields` table DDL, exposed as plain `&str` consts.
//!
//! Applied by the composition root alongside the core schema:
//!
//! ```ignore
//! db::ensure_schema(&pool, &[webhooks::STATEMENTS, fields::STATEMENTS]).await?;
//! ```
//!
//! The `resource_id` foreign key resolves because `db::ensure_schema` creates
//! the `resources` table (in `ensure_registry`) before it applies these
//! module statements.

/// `CREATE TABLE` for the `fields` registry table. Idempotent.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS fields (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    resource_id     uuid NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
    name            text NOT NULL,
    field_type      text NOT NULL,
    required        boolean NOT NULL DEFAULT false,
    sortable        boolean NOT NULL DEFAULT false,
    searchable      boolean NOT NULL DEFAULT false,
    is_unique       boolean NOT NULL DEFAULT false,
    display_name    text,
    description     text,
    content_type    text,
    default_value   jsonb,
    enum_values     jsonb,
    validations     jsonb,
    generated_from  jsonb,
    relations       jsonb,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (resource_id, name)
)";

/// Index backing the `?resource_id=` list filter and the cascade lookups.
pub const INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_fields_resource_id ON fields (resource_id)";

/// Every statement needed to create the table and its indexes, in order.
pub const STATEMENTS: &[&str] = &[SCHEMA, INDEX];

/// Teardown statements (tests / `snaapi config reset`).
pub const DROP_STATEMENTS: &[&str] = &["DROP TABLE IF EXISTS fields CASCADE"];
