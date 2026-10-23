# Patterns and anti-patterns

## Ports: static dispatch vs dyn

**Prefer** generics at the composition root (no per-call boxing):

```rust
pub struct AppState<R, C> {
    pub orders: R,
    pub clock: C,
}

// bootstrap
let state = AppState {
    orders: PostgresOrderRepository::connect(&url).await?,
    clock: SystemClock,
};
```

Use `Arc<dyn OrderRepository>` when handlers cannot be generic (some Axum
patterns) or when adapters must be swapped at runtime.

## Mapping at the boundary

```rust
// infrastructure — private row type
struct OrderRow { id: Uuid, status: String, ... }

impl OrderRow {
    fn into_domain(self) -> Result<Order, MappingError> { ... }
    fn from_domain(order: &Order) -> Self { ... }
}
```

Never embed `sqlx::FromRow` on the aggregate.

## Unit of work

- **Default:** one aggregate save = one transaction inside the adapter.
- Introduce `UnitOfWork` only for true multi-aggregate atomicity; keep the trait
  in application/domain ports, implementation in infrastructure.
- Do not pass `&mut Transaction` into domain objects.

## Domain events without event sourcing

1. Aggregate pushes to `Vec<Event>`
2. `save` persists state
3. Application drains `take_events()` and dispatches (or writes outbox in same TX)

Event sourcing (rehydrate from event stream) is a separate decision.

## Read models

Queries that do not need invariants may skip the aggregate:

```rust
pub trait OrderReadPort {
    async fn list_for_customer(&self, id: &CustomerId) -> Result<Vec<OrderSummary>, PortError>;
}
```

Implemented with SQL/`JOIN`s in infrastructure. Do not distort aggregates just to
serve UI lists.

## Anti-patterns

| Smell | Fix |
| --- | --- |
| Anemic aggregates (public fields, logic in services) | Move invariants into root methods |
| `Uuid` / `String` everywhere | Typed IDs and VOs |
| `OrderService` talking to SQL | Port trait + adapter |
| Shared `models.rs` used by HTTP and DB | Separate DTO / row / domain types |
| God `shared` crate | Duplicate small types or define a real shared kernel deliberately |
| Repository per table | Repository per aggregate root |
| Domain depends on Axum extractors | Map in interface layer |
| Transactional logic in handlers | Use case + aggregate |
| Huge aggregates spanning contexts | Split bounded contexts; reference by ID |

## Serde policy

- **Domain:** avoid serde unless VOs are shared as pure data; prefer explicit
  DTOs at the edge.
- **Interface DTOs:** serde freely.
- **Persistence rows:** serde/sqlx freely; map to domain.

## Error mapping sketch

```text
DomainError::EmptyOrder
  → AppError::FailedPrecondition
  → HTTP 422

PortError::NotFound
  → AppError::NotFound
  → HTTP 404

PortError::Conflict (optimistic lock)
  → AppError::Conflict
  → HTTP 409
```

## Minimal test example

```rust
#[test]
fn cannot_add_zero_quantity() {
    let mut order = Order::new(OrderId::new());
    let err = order.add_line(ProductId::new(), Quantity::parse(0).unwrap_err());
    // or:
    let qty = Quantity::parse(1).unwrap();
    assert!(order.add_line(ProductId::new(), Quantity::parse(0).unwrap_err()).is_err());
}
```

Prefer asserting domain errors over HTTP status in unit tests.

## Sources consulted

- https://github.com/llmgraph-ai/hexagonal-rust-template — crate-enforced hexagonal rule
- https://github.com/christiandoxa/axum_ddd — single-crate four-layer Axum starter
- https://github.com/n1nj4t4nuk1/rust-ddd-skeleton — workspace, CQRS, mothers
- https://github.com/Serrucia/Rust-DDD-kickstart — UoW, presentation split
- https://github.com/vertyll/rust-axum-app — modular monolith, static dispatch
- https://github.com/jdomenechb/rust-ddd-example — classic four-layer teaching app
- https://docs.rs/ddd-toolkit — Entity / AggregateRoot / Load-Save ports
- eventually-rs aggregate module — `take_events`, event-sourced roots
