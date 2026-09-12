# config

Charter registry config: parse the registry format (YAML or TOML) into Rust
types, upsert it into the registry metadata tables, and reconstruct it back
out. The crate serializes both formats (`to_yaml` / `to_toml`); CLI export
defaults to TOML (`charter export`, override with `--format yaml` or
`CHARTER_EXPORT_FORMAT=yaml`).

Schema/DDL lives in the [`db`] crate — call `db::ensure_schema(&pool)` to
create the registry (and auth) tables idempotently before importing.

## Schema

Five registry tables:

| Table            | Purpose                                       |
|------------------|-----------------------------------------------|
| `metadata_resources`      | Resource (data-table) definitions                                    |
| `metadata_fields`         | Reusable field **definitions** — globally unique by `name`, not owned by a resource |
| `metadata_resource_fields`| **Bindings**: attaches a definition to a resource with per-resource rules (`required`, `sortable`, `searchable`, `is_unique`, `default_value`, `validations`, `generated_from`) |
| `metadata_permissions`    | Per-(resource, role, action) rules                                   |
| `metadata_webhooks`       | Outbound webhook subscriptions (independent)                         |

A field definition belongs to no resource on its own; `metadata_resource_fields`
is what makes it appear on a resource's schema. The same definition (e.g. a
`title` string, or a `listed_by` relation) can be bound to more than one
resource, each with its own rules — that's the whole point of the split.
`metadata_resource_fields.resource_id` is `ON DELETE CASCADE` (deleting a
resource drops its bindings), `metadata_resource_fields.field_id` is
`ON DELETE RESTRICT` (a definition can't be dropped while anything still
binds it — see [Errors](#errors)). `metadata_permissions.resource_id` is also
`ON DELETE CASCADE`.

Indexes are tuned for the dominant access patterns — *resource → its
bindings* (both directions) and *resource → its permissions* — plus a
covering index on `(resource_id, role, action)` for permission checks:

```text
metadata_idx_resource_fields_resource_id
metadata_idx_resource_fields_field_id
metadata_idx_permissions_resource_id
metadata_idx_permissions_role
metadata_idx_permissions_lookup       -- (resource_id, role, action)
metadata_idx_webhooks_enabled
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
    //    `/registry/{resources,fields,permissions,webhooks}` — not a bulk
    //    import/export. CLI export defaults to TOML; `--format yaml` here.
    let yaml = store.export_yaml().await?;
    println!("{yaml}");

    Ok(())
}
```

`import` is idempotent: re-running with the same config upserts existing rows
by name (resources, webhooks, field definitions) or by composite key
(`(resource_id, field_id)` for bindings, `(resource_id, role, action)` for
permissions). It does **not** prune rows that are absent from the config —
use `Store::prune` (or `delete_resource` / `delete_webhook`) to remove
things explicitly.

## What happens on import

Upsert order is **field definitions → resources → bindings → permissions →
webhooks**: a binding needs both a `field_id` and a `resource_id` already
resolved.

1. The registry rows go into the registry tables inside a single transaction. Either
   everything in the config lands or nothing does.
2. After the transaction commits, for each *enabled* resource the matching
   data table is created via `db::Manager::ensure_table` (standard
   `id / created_at / updated_at / deleted_at / data` shape).
3. A GIN index over `data` is added to each data table, plus a btree
   expression index on `data->>'field'` for every *binding* that is
   `sortable`, `unique`, or on a `relation`-typed field (these are the common
   WHERE / ORDER BY targets).

The data tables and the registry tables share the same `PgPool`, so a
caller can use both `config` and `db::Client` against the same database
without extra wiring.

## Model

```rust
pub struct Config {
    pub resources:   Vec<Resource>,   // each carries its own field bindings
    pub fields:      Vec<Field>,      // reusable definitions, declared once
    pub permissions: Vec<Permission>,
    pub webhooks:    Vec<Webhook>,
}

pub struct Resource {
    pub name: String,
    // ...
    pub fields: Vec<FieldBinding>,    // this resource's bindings
}

pub struct FieldBinding {
    pub field: String,                // definition name, resolved against `Config::fields`
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
    pub default_value: Value,
    pub validations: Vec<Value>,
    pub generated_from: Option<GeneratedFrom>,
}
```

The format is the CLI bulk I/O shape (`charter import config` /
`charter export`). HTTP registry access is per-entity CRUD on
`/registry/fields` (definitions) and
`/registry/resources/{resource}/fields` (bindings). Keys are camelCase
(`resourceName`, `readOnly`, `eventPattern`, …). Complete annotated examples
of both spellings live in `examples/config.yaml` and `examples/config.toml`
— they describe the identical registry, and a unit test asserts they parse
equal. Field types:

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
`generated_from` is likewise opaque, but note its wire/storage shape uses
`source_field` in snake_case (`registry::rules::check_binding_shape` requires
it) even though the YAML/TOML spelling is `sourceField`; `crate::convert`
handles the translation.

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
store.prune(&cfg).await?           // deletes bindings/permissions/resources/webhooks
                                    // missing from `cfg`; never prunes field definitions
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

- `UnknownResource(name)` — a `resources[].fields[]` binding's resource, or a
  `permissions[]` entry, referenced a `resourceName`/resource that wasn't
  declared in `resources[]`.
- `UnknownField(name)` — a `resources[].fields[]` binding's `field` named a
  definition that isn't declared in the top-level `fields[]`.
- `UnknownFieldType` / `UnknownAction` — the database holds a string that
  doesn't match any known variant (schema drift or hand-edited row).
- `DanglingForeignKey { table, resource_id }` — a `metadata_resource_fields`
  or `metadata_permissions` row points at a `resource_id` that no longer
  exists. Should be impossible while the FK constraint is intact; surfaces if
  a caller has disabled or dropped it.
- `Validation` — a resource, field definition, or binding failed the shared
  shape checks in `registry::{Resources,Fields,ResourceFields}`. Changing a
  bound field definition's `type`, or deleting one that's still bound,
  surfaces as `registry::RegistryError::Bound` at the registry layer before
  it ever reaches this crate — `config::Store` doesn't expose a way to do
  either.

Convert with `?` and let it propagate.

## Pruning

`Store::prune` deletes **bindings**, permissions, resources, and webhooks
that are live in the database but absent from the config file. Field
*definitions* are never pruned — a definition with no bindings just sits in
`metadata_fields` unused; remove it explicitly with `charter fields delete`
(which itself refuses while anything still binds it).

## A note on `webhooks[].fieldIds`

`metadata_webhooks.field_ids` round-trips through `import`/`export` like any
other column, but nothing in the server currently reads it — every webhook
delivery carries the full record regardless of this list. Treat it as
reserved for a future payload filter, not a currently-enforced allow-list.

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
