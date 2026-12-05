# Collections and iteration best practices

## Prefer iterators over manual indexing

Use iterator methods (`map`, `filter`, `fold`, `collect`) when the transformation is pure and straightforward. They are often clearer and allow the compiler to optimize.

```rust
let total: i64 = items.iter().map(|i| i.price * i.qty as i64).sum();
```

## Avoid unnecessary allocations

Prefer borrowing (`&[T]`, `&str`) over owned data when the lifetime allows it. Use `Cow` only when you genuinely need sometimes-owned, sometimes-borrowed data.

## Use `Vec` with capacity when size is known

```rust
let mut result = Vec::with_capacity(input.len());
for item in input {
    result.push(transform(item));
}
```

Or simply `.collect()` when the iterator is clear.

## Stream or chunk large collections

When processing large result sets or files, prefer streaming (`futures::Stream`, `tokio::io::AsyncBufRead`) or chunked processing over loading everything into memory.

## Prefer `HashMap` / `HashSet` for lookups

Use `HashMap` or `HashSet` (from `std` or `hashbrown`) for O(1) average-case lookups rather than linear scans of `Vec` when the collection is large or looked up frequently.
