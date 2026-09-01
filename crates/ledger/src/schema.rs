//! The `metadata_ledger` table DDL, exposed as plain `&str` consts.
//!
//! Applied by the caller alongside the core schema:
//!
//! ```ignore
//! db::ensure_schema(&pool, &[ledger::STATEMENTS]).await?;
//! ```
//!
//! Append-only: records are inserted and never updated or deleted. The table
//! has no foreign keys — audit records outlive the entities they describe — so
//! it can be applied in any order relative to the registry tables.

/// `CREATE TABLE` for the append-only `metadata_ledger`. Idempotent.
///
/// `at` is the caller-supplied event time (defaults to `now()`); `created_at`
/// is the immutable write time. `idempotency_key` is an optional unique key.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS metadata_ledger (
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
)";

/// Indexes backing the common audit queries: by action over time, by recency,
/// and a GIN index for `scope @> …` containment filters.
pub const INDEXES: &[&str] = &[
    "CREATE INDEX IF NOT EXISTS metadata_idx_ledger_action_at ON metadata_ledger (action, at DESC)",
    "CREATE INDEX IF NOT EXISTS metadata_idx_ledger_at ON metadata_ledger (at DESC)",
    "CREATE INDEX IF NOT EXISTS metadata_idx_ledger_scope ON metadata_ledger USING gin (scope)",
];

/// Every statement needed to create the table and its indexes, in order.
pub const STATEMENTS: &[&str] = &[SCHEMA, INDEXES[0], INDEXES[1], INDEXES[2]];

/// Teardown statements (tests / `charter config reset`).
pub const DROP_STATEMENTS: &[&str] = &["DROP TABLE IF EXISTS metadata_ledger CASCADE"];
