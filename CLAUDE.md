# AI Agent Guidelines for this Rust Project

## 1. Project Context

- **Primary Language**: Rust (Stable)
- **Build System**: Cargo
- **Conventions**: Standard Cargo workspace structure with modular layouts.

## 2. Commands

| Task | Command |
| --- | --- |
| Build | `cargo build` |
| Run | `cargo run` |
| Compile check | `cargo check` |
| Test all | `cargo test` |
| Run a single test | `cargo test test_name` |
| Lint | `cargo clippy -- -D warnings` |
| Format check | `cargo fmt --check` |

## 3. Mandatory Verification Protocol

Before marking a task complete or committing code, you MUST run these in order:

1. `cargo check` — ensure the code compiles cleanly.
2. `cargo test` — confirm all existing and new tests pass.
3. `cargo clippy -- -D warnings` — catch idiomatic issues, treat lints as errors.
4. `cargo fmt --check` — validate formatting.

Do not report a task as done if any of these fail.

## 4. Code Style & Idiomatic Rust

### Safety

- NEVER use `unsafe` unless strictly required. If unavoidable, document the safety invariants thoroughly.

### Error Handling

- Always handle errors explicitly via `Result` or `Option`; use standard `?` propagation.
- Do NOT use `.unwrap()` or `.expect()` outside of test modules.

### Ownership & Cloning

- MUST call `.clone()` explicitly on non-`Copy` types; avoid hidden or implicit clones.

### Control Flow

- MUST use pattern matching exhaustively; avoid wildcard `_` fallbacks where explicit handling is safer.
- Prefer `if let` and `while let` for single-pattern matching.
- Use iterators and combinators over manual `for` / `while` loops when it reads more clearly.

### Dependencies

- Check `Cargo.toml` before adding external crates. Rely on existing primitives and dependencies whenever possible.

### Documentation

- All public structs, traits, and functions must carry complete markdown doc comments (`///`).

## 5. Testing Strategy

**Default to integration tests.** Prefer testing real behavior through the public API over testing internals, since integration tests survive refactors and verify the contract consumers actually depend on.

### Integration tests (primary)

- This workspace's integration suite lives in the dedicated `tests` workspace member, not in a per-crate `/tests` directory: scenarios are standalone files under `tests/tests/*.rs`, each driving the app through the `TestApp` harness (`tests/src/lib.rs`) — a real Postgres testcontainer plus a real HTTP server on an ephemeral port, no DB mocking. Add new scenarios there.
- Cover end-to-end flows, cross-module interactions, public API contracts, error propagation across boundaries, and async task behavior under a real `tokio` runtime.
- Shared setup and fixtures go in `tests/src/lib.rs` (compositional `TestApp` helpers like `signup_with_role`, `import_registry`) rather than duplicating them per scenario file.
- `crates/*/tests/` directories are reserved for tests that genuinely need crate-internal access unreachable from outside the crate (e.g. injecting a test-only telemetry recorder). If something can only be tested by reaching into private internals, that is usually a signal the public API needs adjusting — reconsider the design before reaching for one of these, or a unit test.

### Unit tests (where applicable)

Reach for a unit test when integration coverage would be indirect, slow, or impractical:

- Pure functions and non-trivial algorithmic logic.
- Parsers, serializers, and state machines with many edge cases.
- Error and boundary branches that are hard to trigger through the public API.
- Invariants on private helpers where a failure would otherwise surface as a confusing integration failure.

Placement:

- Put unit tests in a `mod tests` block at the bottom of the corresponding file.
- Gate them with `#[cfg(test)]` so test-only helpers never leak into the final binary footprint.

### General

- `.unwrap()` and `.expect()` are acceptable inside test code.
- Prefer descriptive test names that state the behavior under test (e.g. `rejects_expired_token`) over naming the function under test.
