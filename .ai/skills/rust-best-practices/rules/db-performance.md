# Database performance best practices

## Avoid N+1 query patterns

When you need related data for many parent rows, load the related data in a single query (or a bounded number of queries) rather than querying once per parent.

N+1 style:

```rust
let posts = sqlx::query_as::<_, Post>("SELECT * FROM posts").fetch_all(&pool).await?;
for post in &posts {
    let author = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(post.user_id)
        .fetch_one(&pool)
        .await?;
    // use author
}
```

Batched or joined:

```rust
let posts = sqlx::query_as::<_, Post>(
    "SELECT p.*, u.name as author_name
     FROM posts p
     JOIN users u ON u.id = p.user_id"
)
.fetch_all(&pool)
.await?;
```

Or load related IDs then fetch in one `IN` query when a join is inconvenient.

## Select only the columns you need

When large text, JSON, or binary columns are not required, project only the needed fields. This reduces memory and network transfer.

```rust
#[derive(sqlx::FromRow)]
struct PostSummary {
    id: i64,
    title: String,
    user_id: i64,
}

let posts = sqlx::query_as::<_, PostSummary>(
    "SELECT id, title, user_id FROM posts WHERE published = true"
)
.fetch_all(&pool)
.await?;
```

## Process large data sets incrementally

When loading the entire result set would exceed memory, stream or paginate.

```rust
// Stream with sqlx (or equivalent)
let mut stream = sqlx::query_as::<_, User>("SELECT * FROM users WHERE subscribed = true")
    .fetch(&pool);

while let Some(user) = stream.next().await {
    let user = user?;
    // process
}
```

Prefer keyset pagination (`WHERE id > $1 ORDER BY id LIMIT $2`) over offset pagination for large tables.

## Add indexes for measured query patterns

Design indexes around frequent, performance-sensitive query patterns. A column appearing in `WHERE`, `ORDER BY`, or `JOIN` does not automatically justify an index. Measure with `EXPLAIN ANALYZE` (or the database's equivalent) on production-like data.

```sql
-- Optimized for WHERE status = ? ORDER BY created_at
CREATE INDEX idx_orders_status_created_at ON orders (status, created_at);
```

## Count without loading full rows

Use `COUNT(*)` or `COUNT(column)` queries when you only need a count. Avoid loading all related rows just to call `.len()`.

```rust
let count: i64 = sqlx::query_scalar(
    "SELECT COUNT(*) FROM comments WHERE post_id = $1 AND approved = true"
)
.bind(post_id)
.fetch_one(&pool)
.await?;
```

## Keep queries out of response rendering

Prepare all data needed for a response before constructing the response type. Queries inside response builders or template-like layers are harder to see and test.
