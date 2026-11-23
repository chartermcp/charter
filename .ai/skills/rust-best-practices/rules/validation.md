# Validation best practices

## Validate at the boundary

Validate and parse external input as early as possible (request handlers, CLI argument parsing, message consumers). Prefer typed structs with `serde` + a validation layer over ad-hoc checks deep in business logic.

```rust
use serde::Deserialize;
use validator::Validate;

#[derive(Deserialize, Validate)]
pub struct CreateOrderRequest {
    #[validate(range(min = 1))]
    quantity: u32,
    #[validate(length(min = 1))]
    sku: String,
}
```

## Prefer typed extraction over manual parsing

Use framework extractors (`Json`, `Query`, `Path`) that fail fast with a clear error when deserialization or validation fails. Map validation errors to consistent 422 responses.

## Keep validation rules close to the type

Attach validation attributes or implement a `validate` method on the input type rather than scattering checks across handlers. This makes the contract explicit and reusable.

## Fail closed

Reject invalid input by default. Do not proceed with partial or defaulted values unless the domain explicitly allows it and the defaults are documented.
