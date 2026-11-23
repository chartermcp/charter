# Handler / routing best practices

## Keep handlers thin

Handlers should extract input, call a service or domain function, and map the result to a response. Avoid embedding business logic, database queries, or complex branching directly in the handler.

```rust
pub async fn create_order(
    State(service): State<Arc<OrderService>>,
    Json(payload): Json<CreateOrderRequest>,
) -> Result<Json<Order>, AppError> {
    let order = service.create(payload.into()).await?;
    Ok(Json(order))
}
```

## Use extractors for input

Prefer typed extractors (`Json`, `Query`, `Path`, `State`) over manual request parsing. Let the framework handle deserialization failures.

## Map domain errors to responses in one place

Convert domain or service errors into HTTP responses (status + body) in a dedicated error type or middleware rather than repeating status logic in every handler.

## Prefer explicit state over globals

Pass shared state (`Arc<AppState>`, pools, config) via the framework's state mechanism. Avoid static mut or process-wide globals for request-scoped data.

## Keep route definitions declarative

Define routes in a central router module. Use nested routers or scopes for versioning or middleware groups when the project already does so.
