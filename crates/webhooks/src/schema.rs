//! The `webhooks` table DDL, exposed as plain `&str` consts.
//!
//! This crate never opens a database connection. The composition root applies
//! these statements alongside the core schema, e.g.:
//!
//! ```ignore
//! db::ensure_schema(&pool, &[webhooks::STATEMENTS]).await?;
//! ```
//!
//! `db` cannot own this DDL: `webhooks → queue → db`, so a `db → webhooks`
//! dependency would be a cycle. Declaring the schema here keeps the bounded
//! context self-describing while the binary owns composition.

/// `CREATE TABLE` for the `webhooks` registry table. Idempotent.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS webhooks (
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
)";

/// Partial-friendly index for the worker's "enabled webhooks" lookups.
pub const INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_webhooks_enabled ON webhooks (enabled)";

/// Every statement needed to create the table and its indexes, in order.
/// Pass to `db::ensure_schema(pool, &[webhooks::STATEMENTS])`.
pub const STATEMENTS: &[&str] = &[SCHEMA, INDEX];

/// Teardown statements (tests / `snaapi config reset`). Pass to
/// `db::drop_schema(pool, &[webhooks::DROP_STATEMENTS])`.
pub const DROP_STATEMENTS: &[&str] = &["DROP TABLE IF EXISTS webhooks CASCADE"];
