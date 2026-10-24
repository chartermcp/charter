# kernel

The shared core of Charter: connection bootstrap, the registry (schema control
plane), the `/v1` records interpreter, persistence ports and adapters, jobs,
and the audit ledger. Higher crates (`server`, `cli`, `mcp_server`, …) depend
on `kernel`; `kernel` depends only on `otel` among workspace crates.

Domain-driven design applies to this meta-model (resources, fields, bindings,
permissions), not to customer jsonb records. See
[docs/architecture.md](../../docs/architecture.md).

## Why it exists

Every database-backed surface (HTTP, CLI, MCP, config import) must share one
validation and persistence path so rules cannot drift. `kernel` holds that
path, plus the ports (`Database`, `Ledger`, `Queue`) that Postgres and SQLite
adapt.

## Modules

| Module | Responsibility |
| --- | --- |
| `connect` / `boot` | Pool, dialect, `ConnectOptions`, `Kernel` composition helper |
| `types` | Wire DTOs and value objects for registry mutations (`FieldType`, `Action`, `RetryPolicy`, …) |
| `validation` | Shared validators and JSON:API error shapes |
| `registry` | Validate-then-persist for resources, fields, bindings, permissions; authz helpers |
| `registry_config` | YAML/TOML config ↔ DB sync, export, diff |
| `db` | `Database` port, row types, repositories, migrations, auth tables |
| `v1` | Data-plane `ResourceService`, actor/context, query parsing (HTTP handlers live in `server`) |
| `ledger` | Append-only audit port and backends (HTTP handlers live in `server`) |
| `jobs` | Background queue port and backends |
| `csv_import` | Parse/coerce/validate CSV for record import |
| `access_token` | PASETO key material helpers |

## Bounded contexts (inside this crate)

- **Registry** — `registry` (ports under `resource` / `field_catalog`, application commands, validate-then-persist services), `types` (`ResourceId` / `FieldId`), registry tables under `db`
- **Records** — `v1` (`ResourceService` + thin `application` helpers); no HTTP framework deps
- **Identity (persistence)** — `db::auth` (application logic stays in `server`; ledger stamps use `AuditSubject`)
- **Delivery / Audit** — `jobs`, webhook metadata, `ledger`

## No environment reads

The kernel parses no environment variables. A pool opens only from a finished
`ConnectOptions` the composition root built (CLI `settings`, serve command,
tests). Library code stays a pure function of its arguments.

## Ports and adapters

```text
registry / v1 / auth repos
        │
        ▼
   Database / Ledger / Queue   ← ports (traits)
        │
        ▼
   Postgres / Sqlite           ← adapters
```

## Usage (connect)

```rust
use kernel::{ConnectOptions, connect};

let pool = connect(&ConnectOptions::new(url)).await?;
```

Repositories and services take `Arc<dyn Database>` (or a façade that holds one).
Classified `kernel::Error` variants (`UniqueViolation`, `ForeignKeyViolation`, …)
map to HTTP status codes in the delivery layer.

## Dependencies

Workspace: `otel` (optional features). External: sqlx, axum (shared types used by
the records service), serde, and related crates listed in `Cargo.toml`.
