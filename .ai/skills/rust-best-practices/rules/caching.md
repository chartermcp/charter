# Caching best practices

## Cache at the right layer

Cache computed results or expensive queries, not raw database rows that are cheap to re-fetch. Prefer caching at the service/query boundary rather than deep inside domain logic.

## Set explicit TTLs

Always set a time-to-live. Avoid unbounded caches that grow without limit.

```rust
// Example with a simple in-memory or redis-backed cache
cache.set_ex("user:123", &user_json, Duration::from_secs(300)).await?;
```

## Invalidate or version cache keys on writes

When data changes, either delete the relevant cache key or use a versioned key so stale data is not served. Prefer explicit invalidation over short TTLs when consistency matters.

## Use locks or single-flight for hot keys

When many requests can miss the same cache key simultaneously, use a lock or a single-flight pattern so only one request performs the expensive work.

## Prefer structured values

Store typed, serializable values (JSON, bincode, etc.) rather than ad-hoc strings. Document the shape of cached data.

## Measure before adding cache

Add caching only after measuring that the uncached path is a bottleneck. Caching adds complexity and invalidation bugs.
