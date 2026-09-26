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

### Comments & Documentation

**Comments are short and explain WHY, not what.** The code already says what it does. Default to writing none, and add one only where a reader would otherwise be puzzled.

- **Public items** (`pub` structs, traits, enums, functions) get a `///` doc comment. One line in most cases — what it's for, plus anything a caller can't see from the signature (panics, errors, ordering, side effects).
- **Private items** get a comment only when the logic is genuinely non-obvious: a workaround, a subtle ordering requirement, a security-relevant choice, a non-intuitive edge case. A private helper with a clear name and five obvious lines needs nothing.
- **Module docs** (`//!`) are one or two sentences saying what lives in the module. Not an essay, and no `# Why this exists` sections.
- **Length**: aim for one line, at most three. If an explanation needs a paragraph, it belongs in the crate README or a design doc, not above a function.
- **Plain language.** Say "stops a token meant for another app being reused here", not "the confused-deputy defense". Avoid insider shorthand ("load-bearing", "fails closed", "composition root", "amplification vector") unless the term is genuinely the clearest option.
- **Don't narrate the diff or the decision process.** No "changed from X", "deliberately not Y", "we could have used Z but". Rejected alternatives belong in the commit message or PR.
- **Don't restate the code.** `// increment the counter` above `count += 1` is noise. Same for comments that just re-say the function name.
- Tests follow the same rule: a descriptive test name usually replaces the comment entirely.

## 5. Testing Strategy

**Default to integration tests.** Prefer testing real behavior through the public API over testing internals, since integration tests survive refactors and verify the contract consumers actually depend on.

### Integration tests (primary)

- This workspace's integration suite lives in the dedicated `tests` workspace member, not in a per-crate `/tests` directory: scenarios are standalone files under `tests/tests/*.rs`, each driving the app through the `TestApp` harness (`tests/src/lib.rs`) — one shared Postgres (a transaction rolls back between tests) plus a real HTTP server on an ephemeral port, no DB mocking. Add new scenarios there. Set `TEST_DATABASE_URL` to use a server that is already running; otherwise the harness starts one Postgres container per process.
- Postgres `TestApp` remains the primary end-to-end suite. A focused SQLite smoke harness (`tests/src/sqlite.rs`, `tests/tests/sqlite_smoke.rs`) covers migrate / CRUD / queue claim / schema manager without rewriting the full suite.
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
