# fields

The fields bounded context, as one self-contained crate: domain + persistence
types, the Postgres schema, the wire inputs, and the admin CRUD HTTP API.

## Why it's its own crate

A `field` describes one column of a user-defined resource (its `type`,
`required`/`sortable`/`searchable` flags, enum values, relation config, …). It's
a real bounded context, so — like `webhooks` — it should own everything about
itself: its row type, its table DDL, its validation rules, and its endpoints.

The catch that makes `fields` different from a leaf context: it's a **core
entity**. `db`'s `resources` load their fields (`ResourceWithRelations { fields:
Vec<FieldRow>, … }`), and `api` / `csv_import` / `openapi` all read `FieldRow`.
If this crate depended on `db`, then `db → fields` (resources need fields) plus
`fields → db` (for `Pool`/`Error`) would be a cycle.

That's why the [`kernel`] crate exists. This crate depends on **`kernel`, not
`db`**, for the pool and error types, so it can own its repository without
cycling. `db` then depends on `fields` and **re-exports** the types
(`pub use fields::{FieldRow, Fields, …}`), so every existing `db::FieldRow` /
`db::Fields` consumer keeps working untouched.

## What it exposes

- **Types + repository** (`repository.rs`) — `FieldRow`, `CreateField`,
  `UpdateField`, `FieldsFilter`, `Cardinality`, `RelationConfig`, and
  `Fields::new(pool)` with `list`/`get`/`create`/`update`/`delete`. Moved here
  from `db` so the context owns its own storage.
- **Schema** (`schema.rs`) — `SCHEMA` / `INDEX` / `STATEMENTS` /
  `DROP_STATEMENTS` as plain `&str` consts. The crate never opens a connection;
  the composition root applies them (see Usage). The `resource_id` foreign key
  resolves because `db` creates the `resources` table before these module
  statements run.
- **Inputs** (`inputs.rs`) — `CreateFieldInput` / `UpdateFieldInput` with their
  `Validate` rules (identifier name, known `type`, enum/relation constraints).
- **Handlers** (`handlers.rs`) — mount with `fields::routes()`. Each field
  resource carries a JSON:API `relationships.resource` member.

## Usage

**1. Apply the schema** at startup, alongside the core tables and any other
context modules (the seam takes one `&[&str]` per context):

```rust
db::ensure_schema(&pool, &[webhooks::STATEMENTS, fields::STATEMENTS]).await?;
```

**2. Mount the HTTP API.** `routes()` is generic over any router state a
`kernel::Pool` can be extracted from, so it merges into a parent router that
owns the auth/setup guards:

```rust
// `impl FromRef<AppState> for Pool` already lets the handlers extract State<Pool>.
let router = Router::new()
    .merge(fields::routes::<AppState>())   // GET|POST /fields, GET|PATCH|DELETE /fields/{id}
    // … other registry routes, then guards …
    .with_state(state);
```

Endpoints: `GET|POST /fields` (list supports `?resource_id=<uuid>`) and
`GET|PATCH|DELETE /fields/{id}`.

**3. Use the repository directly** (e.g. when another layer needs a resource's
fields):

```rust
let fields = fields::Fields::new(pool)
    .list(fields::FieldsFilter { resource_id: Some(resource_id) })
    .await?;
```

## Dependencies

Infrastructure only: [`kernel`] (`Pool`/`Error`), `validation` (JSON:API +
`Valid`), `axum`, plus `sqlx`/`chrono`/`uuid` for storage. It does **not** depend
on `db` (that would cycle) or on any sibling domain crate.

## Not moved

`db` still owns `resources` and `permissions` (the rest of the registry) and the
generic record engine; the YAML config-as-code path for fields still lives in
the `config` crate.
