# config

Snaapi registry config: parse the registry YAML format into Rust types,
upsert it into the `sn_*` metadata tables, and reconstruct it back out.

The same crate that owns the schema is the source of truth for the schema —
calling `ensure_schema(&pool)` creates all four metadata tables idempotently.

## Schema

Four tables, all prefixed `sn_`:

| Table            | Purpose                                       |
|------------------|-----------------------------------------------|
| `sn_resources`   | Resource (data-table) definitions             |
| `sn_fields`      | Field definitions, FK → `sn_resources(id)`    |
| `sn_permissions` | Per-(resource, role, action) rules            |
| `sn_webhooks`    | Outbound webhook subscriptions (independent)  |

`sn_fields.resource_id` and `sn_permissions.resource_id` are foreign keys
with `ON DELETE CASCADE`, so deleting a resource removes its fields and
permissions in one shot.

Indexes are tuned for the dominant access pattern — *resource → its fields*
and *resource → its permissions* — plus a covering index on
`(resource_id, role, action)` for permission checks:

```text
idx_sn_fields_resource_id
idx_sn_permissions_resource_id
idx_sn_permissions_role
idx_sn_permissions_lookup       -- (resource_id, role, action)
idx_sn_webhooks_enabled
```

## Quick start

```rust
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = db::connect_from_env().await?;

    // 1. Ensure registry schema exists.
    config::ensure_schema(&pool).await?;

    // 2. Load a YAML file and apply it.
    let cfg = config::from_path("registry.yaml")?;
    config::import(&pool, &cfg).await?;

    // 3. Round-trip back out (e.g. for `/v1/_registry/export`).
    let yaml = config::export_yaml(&pool).await?;
    println!("{yaml}");

    Ok(())
}
```

`import` is idempotent: re-running with the same YAML upserts existing rows
by name (resources, webhooks) or by `(resource_id, name)` /
`(resource_id, role, action)` (fields, permissions). It does **not** prune
rows that are absent from the YAML — use `delete_resource` /
`delete_webhook` to remove things explicitly.

## What happens on import

1. The registry rows go into `sn_*` inside a single transaction. Either
   everything in the YAML lands or nothing does.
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

The YAML format matches `/v1/_registry/export` and `/v1/_registry/import`:
camelCase keys (`resourceName`, `enableSoftDelete`, `eventPattern`, …) and
flat top-level arrays. Field types:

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
// YAML
config::from_yaml(s)        -> Result<Config>
config::from_path(path)     -> Result<Config>
config::to_yaml(&cfg)       -> Result<String>

// Schema
config::ensure_schema(&pool).await?
config::drop_schema(&pool).await?      // tests / nido config reset

// Sync
config::import(&pool, &cfg).await?
config::delete_resource(&pool, "posts").await?
config::delete_webhook(&pool, "posts-to-slack").await?

// Export
config::export(&pool).await? -> Config
config::export_yaml(&pool).await? -> String
```

## Errors

`config::Error` wraps the underlying causes (`io`, `yaml`, `json`, `sqlx`,
`db::Error`) plus the registry-specific ones:

- `UnknownResource(name)` — a `fields[]` or `permissions[]` entry referenced
  a `resourceName` that wasn't declared in `resources[]`.
- `UnknownFieldType` / `UnknownAction` — the database holds a string that
  doesn't match any known variant (schema drift or hand-edited row).
- `DanglingForeignKey { table, resource_id }` — a `sn_fields` or
  `sn_permissions` row points at a `resource_id` that no longer exists.
  Should be impossible while the FK constraint is intact; surfaces if a
  caller has disabled or dropped it.

Convert with `?` and let it propagate.

## Tests

Unit tests in `src/lib.rs` cover YAML parsing, defaults, and full
round-trip serialization. They run against fixtures inline — no database
required:

```sh
cargo test -p config
```

Integration with a real Postgres is exercised at the application level
(`nido` binary) rather than here, to keep `cargo test -p config` from
needing a `DATABASE_URL`.
