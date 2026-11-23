# Query best practices

## Prefer explicit, readable queries

Write queries that make the intent clear. Prefer joins or subqueries over multiple round-trips when the data is related and the result set is bounded.

```rust
// Clear and explicit
let recent_orders = sqlx::query_as::<_, OrderSummary>(
    r#"
    SELECT o.id, o.total, u.email
    FROM orders o
    JOIN users u ON u.id = o.user_id
    WHERE o.created_at > NOW() - INTERVAL '7 days'
    ORDER BY o.created_at DESC
    LIMIT 50
    "#,
)
.fetch_all(&pool)
.await?;
```

## Use aggregates in the database

Compute counts, sums, and averages in SQL rather than loading rows and aggregating in application code.

```rust
let stats = sqlx::query_as::<_, OrderStats>(
    r#"
    SELECT
        COUNT(*) as order_count,
        COALESCE(SUM(total), 0) as revenue
    FROM orders
    WHERE status = 'paid'
      AND created_at >= $1
    "#,
)
.bind(since)
.fetch_one(&pool)
.await?;
```

## Specify a stable order

Always include an explicit `ORDER BY` when the order matters (pagination, UI lists, exports). Add a unique tie-breaker (usually the primary key) for stable pagination.

```sql
ORDER BY created_at DESC, id DESC
```

## Prefer keyset pagination for large tables

Offset pagination (`LIMIT/OFFSET`) becomes expensive on large tables. Use keyset (cursor) pagination when possible.

```rust
// Keyset: WHERE (created_at, id) < ($1, $2)
sqlx::query_as::<_, Order>(
    "SELECT * FROM orders
     WHERE (created_at, id) < ($1, $2)
     ORDER BY created_at DESC, id DESC
     LIMIT $3",
)
.bind(cursor_created_at)
.bind(cursor_id)
.bind(limit)
.fetch_all(&pool)
.await?;
```

## Keep complex logic in the database or a focused query module

Move non-trivial filtering, sorting, or aggregation into a dedicated query function or module rather than building dynamic SQL strings ad-hoc in handlers.
