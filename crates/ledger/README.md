# ledger

The ledger bounded context, as one self-contained crate: an append-only store
for immutable, structured audit records on Postgres.

## What it's for

Record *what happened* — a subscription created, an order paid, a role granted —
as immutable rows you can trust and trace later. It is built for auditability,
not for metrics, logs, or debugging output. Every flexible field is stored as
`jsonb`.

The surface is deliberately tiny: one `append` call. Records are never updated
or deleted, and reads are intentionally separate from writes (out of scope for
now).

## Why it's its own crate

Like `fields`, it depends on **[`kernel`], not `db`**, for the pool and error
types, so it can own its repository without a cycle. `db` then depends on
`ledger` and **re-exports** its types (`pub use ledger::{Ledger, …}`).

## What it exposes

- **Types + repository** (`repository.rs`) — `Entity`, `AppendRecord`,
  `LedgerRecord`, and `Ledger::new(pool)` with `append`. Optional `with_enrich`
  merges service-level context (service name, environment, …) into every record.
- **Schema** (`schema.rs`) — `SCHEMA` / `INDEXES` / `STATEMENTS` /
  `DROP_STATEMENTS` as plain `&str` consts. The crate never opens a connection;
  the composition root applies them (see Usage). The table has no foreign keys —
  audit records outlive the entities they describe — so apply order is free.
- **Read API** (`handlers.rs`) — mount with `ledger::routes()`. Read-only:
  `GET /ledger` (paginated + filterable) and `GET /ledger/{id}`. There are no
  write endpoints; records are appended in-process via `Ledger::append`.

## Record shape

| column            | type          | notes                                        |
| ----------------- | ------------- | -------------------------------------------- |
| `id`              | `uuid`        | `gen_random_uuid()`                          |
| `action`          | `text`        | required — what happened (e.g. `order.paid`) |
| `subject`         | `jsonb`       | who/what initiated it (`Entity`)             |
| `object`          | `jsonb`       | the entity acted on (`Entity`)               |
| `scope`           | `jsonb`       | tenant/project/env — GIN-indexed             |
| `data`            | `jsonb`       | application payload                          |
| `context`         | `jsonb`       | request/trace metadata; merged with enrich   |
| `idempotency_key` | `text UNIQUE` | optional safe-retry key                      |
| `at`              | `timestamptz` | caller event time (defaults to now())        |
| `created_at`      | `timestamptz` | immutable write time                         |

## Usage

**1. Apply the schema** at startup, alongside the core tables and any other
context modules (the seam takes one `&[&str]` per context):

```rust
db::ensure_schema(&pool, &[fields::STATEMENTS, ledger::STATEMENTS]).await?;
```

**2. Append records:**

```rust
let ledger = ledger::Ledger::new(pool)
    .with_enrich(serde_json::json!({ "service": "billing-api", "env": "prod" }));

ledger
    .append(ledger::AppendRecord {
        action: "subscription.created".to_owned(),
        subject: Some(ledger::Entity {
            kind: "user".to_owned(),
            id: "1".to_owned(),
            label: Some("shreya".to_owned()),
        }),
        object: Some(ledger::Entity {
            kind: "subscription".to_owned(),
            id: "sub_123".to_owned(),
            label: None,
        }),
        scope: Some(serde_json::json!({ "org": "acme", "project": "billing" })),
        data: Some(serde_json::json!({ "plan": "pro", "interval": "month" })),
        idempotency_key: Some("evt_abc".to_owned()),
        ..Default::default()
    })
    .await?;
```

A repeat `append` with the same `idempotency_key` writes nothing and returns the
original record.

**3. Mount the read API** under a parent router that owns the auth/setup guards
(the composition root merges it into `/v1/metadata`, so it is admin-only):

```rust
let router = Router::new()
    .merge(ledger::routes::<AppState>())  // GET /ledger, GET /ledger/{id}
    .with_state(state);
```

`GET /ledger` supports `?_limit=` (default 100, max 1000), `?_offset=`, and the
filters `?action=`, `?subject_type=`, `?subject_id=`. The response carries the
standard pagination `meta` (`limit`, `offset`, `total`, `pages`, `currentPage`).

## Dependencies

Infrastructure only: [`kernel`] (`Pool`/`Error`), `validation` (JSON:API
envelope), `axum`, plus `sqlx`/`serde_json`/`chrono`/`uuid` for storage. It does
**not** depend on `db` (that would cycle) or on any sibling domain crate.

## Not done (deferred)

Hash chaining, write-verification hooks, file/S3 backends, and any read/query API
are out of scope for v1.
