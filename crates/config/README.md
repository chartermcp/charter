# config

Charter registry config: parse the registry format (YAML or TOML) into Rust
types, upsert it into the registry metadata tables, and reconstruct it back
out. The crate serializes both formats (`to_yaml` / `to_toml`); CLI export
defaults to TOML (`charter export`, override with `--format yaml` or
`CHARTER_EXPORT_FORMAT=yaml`).

Schema/DDL lives in the [`db`] crate — call `db::ensure_schema(&pool)` to
create the registry (and auth) tables idempotently before importing.

## Schema

Four registry tables:

| Table            | Purpose                                       |
|------------------|-----------------------------------------------|
| `metadata_resources`   | Resource (data-table) definitions             |
| `metadata_fields`      | Field definitions, FK → `metadata_resources(id)`    |
| `metadata_permissions` | Per-(resource, role, action) rules            |
| `metadata_webhooks`    | Outbound webhook subscriptions (independent)  |

`metadata_fields.resource_id` and `metadata_permissions.resource_id` are foreign keys
with `ON DELETE CASCADE`, so deleting a resource removes its fields and
permissions in one shot.

Indexes are tuned for the dominant access pattern — *resource → its fields*
and *resource → its permissions* — plus a covering index on
`(resource_id, role, action)` for permission checks:

```text
idx_fields_resource_id
idx_permissions_resource_id
idx_permissions_role
idx_permissions_lookup       -- (resource_id, role, action)
idx_webhooks_enabled
```

## Quick start

```rust
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = db::connect(&db::ConnectOptions::new(database_url)).await?;

    // 1. Ensure registry schema exists.
    db::ensure_schema(&pool).await?;

    // 2. Load a config file and apply it. `from_path` picks the parser from
    //    the extension — `.toml` is TOML, anything else is YAML.
    //    `Store` is the database-facing entry point; chain `with_telemetry`
    //    to emit `db.*` spans and `charter.db.*` metrics.
    //    Whole-registry I/O is CLI: `charter import config` / `charter export`.
    let cfg = config::from_path("registry.yaml")?;
    let store = config::Store::new(pool).with_telemetry(telemetry);
    store.import(&cfg).await?;

    // 3. Round-trip back out. HTTP registry access is per-entity CRUD on
    //    `/v1/metadata/{resources,fields,permissions,webhooks}` — not a bulk
    //    import/export. CLI export defaults to TOML; `--format yaml` here.
    let yaml = store.export_yaml().await?;
    println!("{yaml}");

    Ok(())
}
```

`import` is idempotent: re-running with the same config upserts existing rows
by name (resources, webhooks) or by `(resource_id, name)` /
`(resource_id, role, action)` (fields, permissions). It does **not** prune
rows that are absent from the config — use `delete_resource` /
`delete_webhook` to remove things explicitly.

## What happens on import

1. The registry rows go into the registry tables inside a single transaction. Either
   everything in the config lands or nothing does.
2. After the transaction commits, for each *enabled* resource the matching
   data table is created via `db::Manager::ensure_table` (standard
   `id / created_at / updated_at / deleted_at / data` shape).
3. A GIN index over `data` is added to each data table, plus a btree
   expression index on `data->>'field'` for every field that is `sortable`,
   `unique`, or a `relation` (these are the common WHERE / ORDER BY
   targets).

The data tables and the registry tables share the same `PgPool`, so a
caller can use both `config` and `db::Client` against the same database
without extra wiring.

## Model

```rust
pub struct Config {
    pub resources:   Vec<Resource>,
    pub fields:      Vec<Field>,
    pub permissions: Vec<Permission>,
    pub webhooks:    Vec<Webhook>,
}
```

The format is the CLI bulk I/O shape (`charter import config` /
`charter export`). HTTP registry access is per-entity CRUD on
`/v1/metadata/{resources,fields,permissions,webhooks}`. Keys are camelCase
(`resourceName`, `readOnly`, `eventPattern`, …) in flat top-level arrays.
Complete annotated examples of both spellings live in
`examples/config.yaml` and `examples/config.toml` — they describe the identical
registry, and a unit test asserts they parse equal. Field types:

```text
string | number | boolean | datetime | timestamp
json   | uuid   | text    | enum     | relation
```

Permission actions: `create | read | update | delete`. Roles are not
declared explicitly — they're created implicitly from whatever `role:`
strings appear in `permissions[]`.

`validations`, `filters`, and `checks` are stored as `serde_json::Value`
to preserve the polymorphic rule shapes (`minLength` carries `value`,
`regex` carries `pattern` + `flags`, etc.) without lossy validation.

## API surface

```rust
// Parse
config::from_yaml(s)        -> Result<Config>
config::from_toml(s)        -> Result<Config>
config::from_path(path)     -> Result<Config>   // `.toml` -> TOML, else YAML
config::to_yaml(&cfg)       -> Result<String>
config::to_toml(&cfg)       -> Result<String>   // CLI `charter export` default

// Schema (lives in the db crate)
db::ensure_schema(&pool).await?
db::drop_schema(&pool).await?      // tests / charter config reset

// Database access — one entry point, telemetry optional
let store = config::Store::new(pool);                  // otel::noop() by default
let store = store.with_telemetry(telemetry);           // db.* spans + charter.db.* metrics

// Sync
store.import(&cfg).await?
store.delete_resource("posts").await?
store.delete_webhook("posts-to-slack").await?

// Export
store.export().await? -> Config
store.export_yaml().await? -> String
// TOML: config::to_toml(&store.export().await?) — CLI default format
```

There is deliberately no free-function shortcut past `Store`: an
uninstrumented path a caller can reach by accident is how the ledger's
telemetry silently went missing.

## Errors

`config::Error` wraps the underlying causes (`io`, `yaml`, `toml`, `json`,
`sqlx`, `db::Error`) plus the registry-specific ones:

- `UnknownResource(name)` — a `fields[]` or `permissions[]` entry referenced
  a `resourceName` that wasn't declared in `resources[]`.
- `UnknownFieldType` / `UnknownAction` — the database holds a string that
  doesn't match any known variant (schema drift or hand-edited row).
- `DanglingForeignKey { table, resource_id }` — a `metadata_fields` or
  `metadata_permissions` row points at a `resource_id` that no longer exists.
  Should be impossible while the FK constraint is intact; surfaces if a
  caller has disabled or dropped it.

Convert with `?` and let it propagate.

## Tests

Unit tests in `src/lib.rs` cover YAML and TOML parsing, defaults, and full
round-trip serialization. They run against inline fixtures plus the two
`examples/` files — no database required:

```sh
cargo test -p config
```

Integration with a real Postgres is exercised at the application level
(`charter` binary) rather than here, to keep `cargo test -p config` from
needing a `DATABASE_URL`.
