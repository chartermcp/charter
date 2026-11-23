# Error handling best practices

## Prefer `Result` and explicit propagation

Use `Result<T, E>` for recoverable errors. Propagate with `?` and add context with `map_err` or a context crate (`anyhow`, `thiserror`) rather than panicking in library or handler code.

```rust
pub async fn create_order(data: CreateOrderData) -> Result<Order, OrderError> {
    let order = Order::create(data).await?;
    inventory.reserve(&order).await.map_err(|e| OrderError::Inventory(e))?;
    Ok(order)
}
```

## Define domain errors with `thiserror`

Create focused error enums for domain boundaries. Implement `std::error::Error` via `thiserror` so errors can be nested and reported cleanly.

```rust
#[derive(Debug, thiserror::Error)]
pub enum OrderError {
    #[error("inventory reservation failed: {0}")]
    Inventory(#[from] InventoryError),

    #[error("order {id} not found")]
    NotFound { id: i64 },

    #[error("validation failed: {0}")]
    Validation(String),
}
```

## Add context at the boundary

Attach structured context (request id, user id, order id) when converting internal errors into responses or logs. Prefer typed context over string formatting alone.

```rust
impl OrderError {
    pub fn with_context(self, order_id: i64) -> Self {
        // attach or wrap as appropriate for your error type
        self
    }
}
```

## Distinguish library vs application errors

- Library code: return specific `Result` types; avoid `anyhow` in public APIs.
- Application/handler code: `anyhow` or a top-level app error is acceptable for rapid context, but convert to a stable response error before sending to clients.

## Do not panic in production paths

Reserve `unwrap`/`expect` for invariants that are truly unrecoverable (startup, tests, or programmer bugs). In request handlers and background tasks, propagate or log-and-recover.

## Map errors to HTTP responses consistently

Define a single place (middleware or extractor) that maps domain errors to status codes and response bodies. Keep the mapping explicit and testable.
