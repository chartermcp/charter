# HTTP client best practices

## Set timeouts

Always configure connect and request timeouts. Unbounded waits can exhaust connection pools or hang tasks.

```rust
let client = reqwest::Client::builder()
    .timeout(Duration::from_secs(10))
    .connect_timeout(Duration::from_secs(3))
    .build()?;
```

## Use a shared client

Create one `reqwest::Client` (or equivalent) and share it (via `Arc` or application state). Do not create a new client per request.

## Retry only idempotent operations

Retry GET, HEAD, and safe PUT/DELETE when appropriate. Avoid automatic retries on non-idempotent POSTs unless the endpoint supports idempotency keys.

## Propagate context

Forward request IDs or tracing headers when calling downstream services so logs can be correlated.

## Handle status codes explicitly

Do not assume a 2xx. Map unexpected status codes to domain errors with enough context to debug.

```rust
let resp = client.get(url).send().await?;
if !resp.status().is_success() {
    return Err(Error::Upstream {
        status: resp.status().as_u16(),
        body: resp.text().await.unwrap_or_default(),
    });
}
```

## Limit response size

When downloading untrusted content, enforce a maximum body size to avoid memory exhaustion.
