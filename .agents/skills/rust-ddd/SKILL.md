---
name: rust-ddd
description: >-
  Domain-Driven Design and Rust style for this repo: bounded contexts,
  aggregates, value objects, ports/adapters, and the Charter reading of the
  Google Rust style guide. Use when designing, scaffolding, or reviewing Rust
  backends, or when checking formatting, imports, module layout, ownership,
  or API shape.
paths:
  - "**/*.rs"
  - "**/Cargo.toml"
  - "**/Cargo.lock"
---

# Rust Domain-Driven Design

Apply this skill when creating or changing Rust domain code, APIs, or service
layout. Prefer the type system over ceremony: small aggregates, typed IDs,
inward dependencies, and compile-time wiring.

Synthesized from common Rust DDD practice and public examples
(`hexagonal-rust-template`, `axum_ddd`, `rust-ddd-skeleton`,
`Rust-DDD-kickstart`, modular-monolith Axum layouts, `ddd-toolkit`,
`eventually-rs`).

## When to use

- Scaffolding a Rust API/service with domain layers
- Adding a bounded context, aggregate, use case, or repository
- Reviewing whether HTTP/DB types leaked into domain
- Choosing workspace vs single-crate layout

## Non-goals

- Do not force event sourcing, CQRS buses, or a DDD crate unless the user asks
- Do not split crates/modules before a second bounded context exists
- Do not put repositories on non-root entities

## Style

Formatting, imports, ownership, and API shape: [references/style.md](references/style.md).

When that file disagrees with something else, stop at the first match:

1. Workspace clippy and `CLAUDE.md` (stricter: no `unwrap` / `expect` outside tests).
2. The dependency rule and layouts in this skill (async ports stay; do not flatten crates).
3. The [Google Rust style guide](https://google.github.io/styleguide/rustguide.html).

---

## The one rule

**Dependencies point inward.** Domain never imports application, infrastructure,
or HTTP crates. The compiler is the linter—prefer Cargo crate boundaries when
the project is large enough.

```
presentation / adapters  →  application  →  domain
         \________________ adapters implement domain ports _______/
composition root (bootstrap/server) wires concrete types once
```

| Layer | Owns | May depend on |
| --- | --- | --- |
| **Domain** | Aggregates, entities, VOs, domain errors/events, **port traits** | `std` + tiny pure crates only (`thiserror`, `uuid`, `time`/`chrono` if needed) |
| **Application** | Use cases/commands/queries, DTOs, orchestration | Domain ports only |
| **Infrastructure** | DB, HTTP clients, mail, clocks, ID generators | Domain + app as needed |
| **Interface / Presentation** | Axum/Actix/CLI handlers, request/response mapping | Application use cases |
| **Bootstrap** | Config, DI, router | Everything; imported by nothing |

---

## Choose a layout

### A. Single crate (start here)

Good for one bounded context or a spike (pattern from `axum_ddd`):

```text
src/
  domain/<context>/   # entities, value_objects, ports
  application/<uc>/   # one module per use case
  infrastructure/     # adapters (postgres, in_memory, …)
  interface/http/     # thin handlers
  bootstrap.rs        # composition root
  main.rs
```

### B. Workspace by layer (compiler-enforced)

Good when adapters must not leak (pattern from `hexagonal-rust-template`):

```text
crates/
  domain/        # no web/db deps in Cargo.toml
  application/   # depends on domain
  adapters/      # http + persistence; depends on application + domain
  server/        # binary; wires adapters → use cases
```

### C. Modular monolith / multi-context

One module (or crate) per **bounded context**; each has domain/application/infrastructure.
Cross-context references use **IDs only**, never ORM joins across contexts.
`bootstrap` is the only place that names concrete adapters.

```text
src/
  identity/{domain,application,infrastructure}/
  billing/{domain,application,infrastructure}/
  shared/          # tiny shared kernels only (Money, Clock port)—avoid a dumping ground
  bootstrap/
```

**Default recommendation:** start with **A**; move to **B** or **C** when a second
context or a hard dependency firewall is needed.

For aggregate-oriented folder layouts and naming, see
[references/layout.md](references/layout.md).

---

## Building blocks (Rust idioms)

### Value objects

- Newtype wrappers (`Email(String)`, `Money { amount, currency }`)
- Validate in `TryFrom` / `parse` constructors; no public invalid state
- Pair `parse` with `FromStr` so callers can use the standard trait
- Equality by **value**; prefer `Copy`/`Clone` when cheap
- No identity, no lifecycle

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Email(String);

impl Email {
    pub fn parse(raw: impl AsRef<str>) -> Result<Self, DomainError> {
        let s = raw.as_ref().trim();
        if !s.contains('@') {
            return Err(DomainError::InvalidEmail);
        }
        Ok(Self(s.to_ascii_lowercase()))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}

impl std::str::FromStr for Email {
    type Err = DomainError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}
```

### Entity IDs

- Dedicated types (`OrderId`), not raw `Uuid`/`i64` in signatures
- Identity equality on the entity uses the ID, not full structural eq

### Entities vs aggregates

- **Entity:** identity + mutable state; invariants enforced via methods
- **Aggregate root:** consistency boundary; the **only** type a repository loads/saves
- Child entities are reached **through** the root; no `LineItemRepository`
- Keep aggregates **small**—one transactional invariant cluster

```rust
pub struct Order {
    id: OrderId,
    status: OrderStatus,
    lines: Vec<LineItem>,
    events: Vec<OrderEvent>, // uncommitted
}

impl Order {
    pub fn add_line(&mut self, product: ProductId, qty: Quantity) -> Result<(), DomainError> {
        // enforce invariants here—not in the handler or SQL layer
        ...
        self.events.push(OrderEvent::LineAdded { .. });
        Ok(())
    }

    pub fn take_events(&mut self) -> Vec<OrderEvent> {
        std::mem::take(&mut self.events)
    }
}
```

### Domain events

- Recorded on the aggregate; drained on successful save
- Handled in application/infrastructure after persistence (outbox optional)
- Do not require event sourcing unless the domain needs it

### Domain errors

- `thiserror` enums in domain (`InvariantViolation`, `NotFound` as domain concept if meaningful)
- Map to HTTP/SQL errors only at the edges
- Never return `anyhow`/`Box<dyn Error>` from domain APIs

### Ports (repository & friends)

Define traits in **domain** (or application for non-domain ports like mailers):

```rust
pub trait OrderRepository: Send + Sync {
    async fn load(&self, id: &OrderId) -> Result<Option<Order>, PortError>;
    async fn save(&self, order: &mut Order) -> Result<(), PortError>;
}
```

Async ports stay. The Chromium ban on `async` / `.await` does not apply here;
see [references/style.md](references/style.md).

Also common ports: `Clock`, `IdGenerator`, `EventDispatcher`, `UnitOfWork` (if
multi-aggregate transactions are truly required).

**Rust preference:** native `async fn` in traits (Rust 1.75+) and **generic static
dispatch** in use cases/`bootstrap` over `Arc<dyn Trait>` when practical. Use
`async_trait` / dyn only when object safety is required.

Repositories operate on **aggregate roots only**. Multi-row consistency for one
aggregate is an **adapter** concern (one port method → one DB transaction). Avoid
leaking transaction handles into domain.

---

## Application layer

- **One use case = one command/query + handler** (or a focused service method)
- Load aggregate → call domain methods → save → publish events
- No HTTP types (`Request`, `Json`, status codes) and no SQL types
- Map domain errors → application errors; interface maps those → status codes

```rust
pub struct PlaceOrder<'a, R: OrderRepository, C: Clock> {
    pub orders: &'a R,
    pub clock: &'a C,
}

impl<R: OrderRepository, C: Clock> PlaceOrder<'_, R, C> {
    pub async fn execute(&self, cmd: PlaceOrderCommand) -> Result<OrderId, AppError> {
        let mut order = Order::place(cmd, self.clock.now())?;
        self.orders.save(&mut order).await?;
        Ok(order.id().clone())
    }
}
```

CQRS (optional): separate command vs query paths; queries may use read models /
SQL projections without going through aggregates when reads are simple.

---

## Infrastructure & interface

- Adapters **implement** ports; map DB rows ↔ domain types at the boundary
- Keep SQL/JSON models private to infrastructure (`OrderRow`, not on the aggregate)
- Handlers: parse → call use case → map result; no business rules
- In-memory adapters first for tests; swap Postgres/Redis in `bootstrap` only

---

## Testing strategy

| Level | What | How |
| --- | --- | --- |
| Domain unit | Invariants, VO parsing | Pure tests; no tokio/DB |
| Use case | Orchestration | In-memory ports / mothers (fixtures) |
| Adapter | SQL mapping | DB testcontainer or `sqlx::test` |
| E2E | HTTP → wiring | Optional; few smoke paths |

Prefer **mother/fixture builders** for aggregates over giant `Default` dumps.

---

## Checklist (every change)

1. Did domain gain a framework/DB/serde-heavy dependency? **Reject** (serde on VOs only if justified and still pure).
2. Is there a repository for a non-root? **Reject**.
3. Are cross-context references IDs only? **Required**.
4. Are invariants in aggregate methods, not handlers? **Required**.
5. Is wiring confined to bootstrap? **Required**.
6. Can this stay in one crate? Prefer yes until boundaries hurt.

---

## Optional tooling

- Hand-rolled traits are enough for most apps
- [`ddd-toolkit`](https://docs.rs/ddd-toolkit) / `ddd-toolkit-core` if the team wants shared `Entity` / `AggregateRoot` / `Load`/`Save` traits
- Event-sourced stacks (e.g. eventually-style) only when the domain is event-native

Do not add a DDD framework by default.

---

## Agent workflow

1. Ask (or infer) **bounded contexts** and the **aggregate** being changed.
2. Sketch types: IDs, VOs, root, ports, use case input/output.
3. Implement domain first (tests green).
4. Add application use case against port traits.
5. Implement adapter + thin interface.
6. Wire in bootstrap; run `cargo test` / `cargo clippy`.
7. Check formatting, imports, and API shape against [references/style.md](references/style.md).

When scaffolding, prefer the smallest layout that preserves the dependency rule.
Detailed patterns and anti-patterns: [references/patterns.md](references/patterns.md).
