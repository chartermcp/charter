# Convention and style best practices

## Follow project naming conventions

Prefer Rust community conventions in new code, but preserve an established project convention unless a coordinated rename is worthwhile.

| Element | Convention | Example |
| --- | --- | --- |
| Module | snake_case | `order_service` |
| Struct / Enum | PascalCase | `CreateOrder`, `OrderError` |
| Function / Method | snake_case | `create_order` |
| Constant / Static | SCREAMING_SNAKE_CASE | `MAX_RETRIES` |
| Type parameter | single capital or short Pascal | `T`, `E` |
| Lifetime | short lowercase | `'a` |
| File | snake_case.rs | `order_service.rs` |
| Crate | kebab-case or snake_case | `order-service` |

## Prefer clear, idiomatic syntax

Use standard library and common crate helpers when they communicate intent more directly. Do not shorten code when the result is ambiguous or loses useful type information.

| More verbose | Idiomatic alternative |
| --- | --- |
| `if let Some(x) = opt { ... } else { ... }` | `match` or `if let` when clear; prefer early return |
| Manual loop to find | `.iter().find(...)` or `.into_iter().find(...)` |
| `vec.push` in a loop when size is known | `Vec::with_capacity` + push, or `collect` |
| String concatenation with `+` | `format!` or `write!` for clarity |
| `.unwrap()` on Option/Result in non-test code | `?` or explicit handling |

## Use iterators and combinators when they clarify intent

Prefer iterator chains over manual loops when the transformation is straightforward. Fall back to loops when the logic is complex or side-effect heavy.

```rust
let active_names: Vec<String> = users
    .into_iter()
    .filter(|u| u.active)
    .map(|u| u.name)
    .collect();
```

## Keep modules focused

One primary concern per module. Prefer small, focused modules over large files that mix handlers, models, and utilities. Re-export public items from a parent `mod.rs` or `lib.rs` when a clean public API is useful.

## Write comments that explain why

Prefer clear names and small functions over comments that restate an operation. Add concise comments for non-obvious constraints, tradeoffs, workarounds, or external behavior that the code cannot express by itself. Keep comments accurate when behavior changes.

## Run `cargo fmt` and `cargo clippy`

Format with `cargo fmt` before committing. Address `cargo clippy` warnings (especially `clippy::pedantic` or project-configured lints) for new code. Do not silence lints without a short justification.
