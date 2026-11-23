# Events and notifications

## Prefer explicit event types

Model domain events as enums or structs rather than stringly-typed messages. This keeps the contract clear and type-checked.

```rust
#[derive(Debug, Clone)]
pub enum OrderEvent {
    Created { order_id: i64, user_id: i64 },
    Paid { order_id: i64, amount: i64 },
    Cancelled { order_id: i64, reason: String },
}
```

## Keep publishers thin

Emit events from the place where the state change is committed (after a successful transaction). Avoid emitting events from deep inside helper functions where the surrounding context is unclear.

## Make handlers idempotent

Event handlers (email, webhooks, analytics) should tolerate duplicate delivery. Use unique keys or conditional writes.

## Prefer async channels or a message bus for decoupling

For in-process fan-out, a `tokio::sync::broadcast` or `mpsc` channel is often sufficient. For cross-service or durable delivery, use a message broker or outbox pattern.

## Log and handle handler failures

When an event handler fails, log the event and error. Decide explicitly whether the failure should be retried, dead-lettered, or ignored.

## Avoid heavy work in the publisher

Do not perform slow I/O (external API calls, large queries) while publishing. Hand that work off to a handler or background task.
