# Migrations best practices

## Keep migrations small and focused

Each migration should do one logical thing (add a table, add a column, create an index). Avoid mixing unrelated schema changes in a single migration.

## Make migrations reversible when practical

Provide a `down` migration when the change can be safely reversed. Document irreversible steps (data backfills, column drops) clearly.

## Use explicit constraints

Add foreign keys, unique constraints, and check constraints in the migration rather than relying on application code alone.

```sql
-- Example (sqlx / raw SQL style)
CREATE TABLE orders (
    id BIGSERIAL PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id),
    status TEXT NOT NULL CHECK (status IN ('pending', 'paid', 'cancelled')),
    total BIGINT NOT NULL CHECK (total >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_orders_user_id_created_at ON orders (user_id, created_at DESC);
```

## Add indexes for measured query patterns

Add indexes that support the queries the application actually runs. Verify with `EXPLAIN ANALYZE` on realistic data before and after.

## Avoid locking production tables longer than necessary

For large tables, prefer concurrent index creation (`CREATE INDEX CONCURRENTLY`) when the database supports it, and split data backfills into batched migrations.

## Version and order migrations deterministically

Use a consistent naming scheme (timestamp prefix or sequential) so migrations apply in a predictable order across environments.
