# Async tasks and background work

## Prefer channels or a durable queue for work that must not be lost

`tokio::spawn` is fine for fire-and-forget work that can be lost on process crash. Use a persistent queue (or database-backed job table) when the work needs retries or durability.

```rust
// Fire-and-forget (ok for logging, metrics, etc.)
tokio::spawn(async move {
    let _ = record_metric(event).await;
});

// Durable — prefer a queue when failure matters
// queue.enqueue(ProcessOrder { order_id }).await?;
```

## Bound concurrency

Do not spawn an unbounded number of tasks. Use a semaphore, a worker pool, or a channel with a fixed number of consumers.

```rust
let semaphore = Arc::new(Semaphore::new(10));
for job in jobs {
    let permit = semaphore.clone().acquire_owned().await?;
    tokio::spawn(async move {
        let _permit = permit;
        process(job).await;
    });
}
```

## Make tasks idempotent when possible

Background work should be safe to retry. Use unique keys, conditional updates, or idempotency tokens so re-processing the same job does not produce duplicate side effects.

## Propagate cancellation

Respect `tokio::select!` or task cancellation where appropriate. Avoid holding locks or open transactions across long awaits without a clear ownership story.

## Log failures with context

When a background task fails, log the error with enough context (job id, entity id) to diagnose it later. Prefer structured logging.
