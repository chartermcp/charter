# kernel

The shared persistence kernel: the Postgres pool alias, the structured database
error type, and connection bootstrap. It is the lowest layer of the workspace —
it depends on nothing else internally, and everything database-backed depends on
it.

## Why it exists

Database-backed crates need a shared `Pool`, `Error`, and `connect` without
depending on the rest of the data layer. Pulling those into `kernel` keeps the
graph acyclic: higher crates depend on `kernel`, and `db` re-exports the same
items (`pub use kernel::{Pool, Error, …}`) so existing `db::Pool` / `db::Error`
call sites stay unchanged.

## What it exposes

- **`Pool`** — `sqlx::PgPool`, re-exported under a stable name. Cheap to clone;
  shared by every repository.
- **`Error`** — the structured database error. `From<sqlx::Error>` classifies
  raw failures into `UniqueViolation` / `ForeignKeyViolation` /
  `NotNullViolation` / `CheckViolation` (carrying the constraint/column name)
  and falls back to `Sqlx` / `InvalidJsonKey`. This classification is what lets
  the HTTP layers map, say, an FK violation to a 400.
- **`Result<T>`** — `std::result::Result<T, Error>`.
- **`STANDARD_COLUMNS`** — the canonical `(name, data_type)` shape every managed
  table shares (`id`, `created_at`, `updated_at`, `deleted_at`, `data`).
- **`ConnectOptions`** — the connection settings `connect` needs: `url` and
  `max_connections` (defaults to `DEFAULT_MAX_CONNECTIONS`, 10).
- **`connect`** — open a pool from an explicit `ConnectOptions`.

## No environment reads

The kernel parses no environment variables. It has no `connect_from_env`, and
`Error` has no `EnvMissing` variant — a pool is opened only from a
`ConnectOptions` value the caller built.

Resolving where those settings come from belongs to the composition root. The
CLI reads them in [`crates/cli/src/settings.rs`](../cli/src/settings.rs)
(`database_url()`, `env_number`) and wires them in commands such as
[`crates/cli/src/commands/serve.rs`](../cli/src/commands/serve.rs):

```rust
// crates/cli/src/commands/serve.rs (via settings::)
let database_url = crate::settings::database_url()?;
let max_connections =
    crate::settings::env_number("DATABASE_MAX_CONNECTIONS", |key| std::env::var(key))?
        .unwrap_or(db::DEFAULT_MAX_CONNECTIONS);

let options = db::ConnectOptions::new(database_url).with_max_connections(max_connections);
```

A URL carrying credentials stays out of shell history and `ps` that way, and the
pool size follows it so deployment config lives in one place. What reaches the
kernel is only the finished `ConnectOptions`, so library code stays a pure
function of its arguments — which is also what makes it testable without
mutating process-global state.

## Usage

A repository owns a `Pool` and returns `kernel::Result`. Because
`From<sqlx::Error> for Error` is in scope, `?` on any sqlx call classifies the
error for free:

```rust
use kernel::{Pool, Result};
use uuid::Uuid;

pub struct Things {
    pool: Pool,
}

impl Things {
    pub const fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<ThingRow>> {
        let row = sqlx::query_as::<_, ThingRow>("SELECT * FROM things WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool) // sqlx::Error -> kernel::Error via `?`
            .await?;
        Ok(row)
    }
}
```

Callers match on the classified variants to choose a status code:

```rust
use kernel::Error;

match things.create(input).await {
    Ok(row) => /* 201 */,
    Err(Error::UniqueViolation { constraint, .. }) => /* 409 conflict */,
    Err(Error::ForeignKeyViolation { .. }) => /* 400 bad request */,
    Err(Error::NotNullViolation { column }) => /* 422 missing field */,
    Err(other) => /* 500, and log `other` */,
}
```

The composition root opens the pool once and shares it:

```rust
use kernel::{ConnectOptions, connect};

// `url` came from a flag, a config file, or the environment — the kernel
// doesn't care which.
let pool = connect(&ConnectOptions::new(url)).await?;

// ...or size the pool explicitly:
let pool = connect(&ConnectOptions::new(url).with_max_connections(32)).await?;
```

## Dependencies

`sqlx` (postgres, runtime-tokio) and `thiserror`. No internal dependencies — by
design, this is the leaf everything else sits on.
