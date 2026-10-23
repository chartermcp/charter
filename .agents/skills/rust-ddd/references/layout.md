# Layout recipes

## Aggregate-first modules (within a context)

Prefer grouping by aggregate/context, not by technical stereotype alone:

```text
ordering/
  domain/
    order/
      mod.rs           # re-exports
      order.rs         # aggregate root
      order_id.rs
      line_item.rs
      events.rs
      errors.rs
    ports.rs           # OrderRepository, etc.
  application/
    place_order.rs
    cancel_order.rs
    get_order.rs       # query
  infrastructure/
    persistence/
      postgres_order_repository.rs
      in_memory_order_repository.rs
  interface/
    http/
      orders.rs
```

Stereotype folders (`entities/`, `value_objects/`) are fine for tiny contexts;
switch to aggregate folders once more than one root exists.

## Use-case folder (CQRS-style)

From `rust-ddd-skeleton`-like layouts:

```text
application/create_order/
  create_order_command.rs
  create_order_handler.rs
  create_order_response.rs
```

Use this when commands/queries proliferate; otherwise one file per use case is
enough.

## Workspace Cargo.toml sketch (layer crates)

```toml
# domain/Cargo.toml — keep deps minimal
[dependencies]
thiserror = "2"
uuid = { version = "1", features = ["v7", "serde"] }

# application/Cargo.toml
[dependencies]
domain = { path = "../domain" }

# adapters/Cargo.toml
[dependencies]
domain = { path = "../domain" }
application = { path = "../application" }
axum = "0.8"
sqlx = { version = "0.8", features = ["runtime-tokio", "postgres"] }

# server/Cargo.toml
[dependencies]
adapters = { path = "../adapters" }
application = { path = "../application" }
domain = { path = "../domain" }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

`domain` must not depend on `axum`, `sqlx`, `redis`, `reqwest`, etc.

## Bounded-context crate (multi-context workspace)

```text
libs/
  ordering/     # full vertical slice
  identity/
  shared/       # optional kernel — keep tiny
apps/
  api/          # composition + HTTP
```

Each `libs/<context>` may internally use domain/application/infrastructure
modules. Public `lib.rs` re-exports only what other contexts and the app need.
