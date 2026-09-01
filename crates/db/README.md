# db

Postgres helpers for charter. Provides a connection pool factory, a `Manager`
for schema operations (DDL), and a `Client` for row operations (DML) against
tables that share a standard shape.

## Standard table shape

Every table managed by this crate has the same columns:

| Column       | Type          | Notes                                  |
|--------------|---------------|----------------------------------------|
| `id`         | `uuid`        | Primary key, defaults to `gen_random_uuid()` |
| `created_at` | `timestamptz` | Defaults to `now()`                    |
| `updated_at` | `timestamptz` | Set explicitly on every update          |
| `deleted_at` | `timestamptz` | Nullable; non-null means soft-deleted   |
| `data`       | `jsonb`       | Application payload, defaults to `{}`   |

## Configuration

Passed in as a `ConnectOptions` (re-exported from `kernel`). This crate reads no
environment variables — resolving these values is the caller's job, and
`charter serve` does it by reading `DATABASE_URL` (from the environment or
`./.env`); there is no flag for the URL.

| Field             | Required | Default | Purpose                    |
|-------------------|----------|---------|----------------------------|
| `url`             | yes      | —       | libpq-style connection URL |
| `max_connections` | no       | `10`    | Pool size                  |

## Quick start

```rust
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Open a shared pool from explicit settings.
    let pool = db::connect(&db::ConnectOptions::new(database_url)).await?;

    // 2. DDL via Manager.
    let manager = db::Manager::new(pool.clone());
    manager.ensure_table("users").await?;
    manager.ensure_data_gin_index("users").await?;
    manager.ensure_index("users", &["created_at"], false).await?;

    // 3. DML via Client.
    let client = db::Client::new(pool);

    let row = client.insert("users", &json!({"email": "a@b.com"})).await?;
    let again = client.get("users", row.id).await?;
    let matches = client.find("users", &json!({"email": "a@b.com"}), 10).await?;

    client.patch("users", row.id, &json!({"name": "Ada"})).await?;
    client.delete("users", row.id).await?; // soft delete

    Ok(())
}
```

## Manager — schema operations

```rust
let m = db::Manager::new(pool.clone());

m.ensure_table("users").await?;        // CREATE TABLE IF NOT EXISTS
m.table_exists("users").await?;        // -> bool
m.table_is_current("users").await?;    // -> bool (all standard columns present, right types)
m.drop_table("users").await?;

// Column indexes
m.ensure_index("users", &["created_at"], false).await?;     // btree
m.ensure_index("users", &["data"], true).await?;            // unique btree

// JSONB indexes (inside the `data` column)
m.ensure_data_gin_index("users").await?;                    // GIN over all of data; speeds up Client::find
m.ensure_data_key_index("users", "email", true).await?;    // UNIQUE btree on data->>'email'
m.ensure_data_path_index("users", &["address", "city"], false).await?; // btree on data->'address'->>'city'
```

Pick by access pattern:

| Need                                          | Use                                  |
|-----------------------------------------------|--------------------------------------|
| `WHERE data @> '{...}'` (containment)         | `ensure_data_gin_index`              |
| `WHERE data->>'email' = $1` (equality/sort)   | `ensure_data_key_index`              |
| `WHERE data->'address'->>'city' = $1`         | `ensure_data_path_index`             |
| Uniqueness across a jsonb key                 | `ensure_data_key_index(..., true)`   |

Index names are derived deterministically from the table + key/path, so calls
are idempotent. Keys are escaped before being embedded in DDL; embedded NUL
bytes and empty segments are rejected with `Error::InvalidJsonKey`.

## Client — row operations

All reads and updates ignore soft-deleted rows by default.

```rust
let c = db::Client::new(pool.clone());

// Insert / read
let r = c.insert("users", &json!({"email":"a@b"})).await?;
let one = c.get("users", r.id).await?;                       // Option<Record>
let many = c.list("users", 50, 0).await?;                    // limit, offset
let hits = c.find("users", &json!({"email":"a@b"}), 50).await?; // jsonb @>

// Update
c.update("users", r.id, &json!({"email":"new@b"})).await?;   // replace data
c.patch ("users", r.id, &json!({"name":"Ada"})).await?;      // shallow merge

// Counts
let n = c.count("users").await?;

// Delete
c.delete     ("users", r.id).await?; // soft (sets deleted_at)
c.restore    ("users", r.id).await?; // clears deleted_at
c.hard_delete("users", r.id).await?; // permanent
```

Need something the high-level API doesn't cover? Get the raw pool:

```rust
let pool: &sqlx::PgPool = c.pool();
```

## Table name truncation

Postgres caps identifiers at 63 bytes. `safe_table_name` normalizes input to
`[a-z0-9_]`, prefixes a leading digit (or an empty name) with `_` so the result
is a legal identifier, and — for inputs over 63 bytes — truncates and appends
`_<8 hex>` derived from `sha256` of the *original* name. Same input always
yields the same output, and re-applying it changes nothing, so callers can
ignore the limit.

A resource's table is its name verbatim. Keeping resource tables clear of
Charter's own is the job of the reserved `metadata_` prefix, not this function:
every table Charter creates for itself is `metadata_*`, and a resource may not
be named that (`registry::rules::not_reserved_table_prefix`, with
`Manager::ensure_table` refusing it as well).

```rust
let t = db::safe_table_name("users");                    // -> "users"
let t = db::safe_table_name("User-Events");              // -> "user_events"
let t = db::safe_table_name(&"x".repeat(120));           // -> 63-char "xxxx..._abcd1234"
```

`Manager` and `Client` apply this automatically; you usually don't need to
call it yourself.

## Record

```rust
pub struct Record {
    pub id: uuid::Uuid,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
    pub deleted_at: Option<chrono::DateTime<chrono::Utc>>,
    pub data: serde_json::Value,
}
```

Implements `Serialize`/`Deserialize`, so it flows directly through axum
handlers as JSON.

## Errors

`db::Error` is a thin enum wrapping `sqlx::Error`, with the constraint
violations classified into their own variants. Convert with `?` and let it
propagate.
