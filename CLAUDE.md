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

When writing or reviewing Rust in the app crates, apply [`.ai/skills/rust-best-practices/SKILL.md`](.ai/skills/rust-best-practices/SKILL.md) (handlers, DB, security, jobs, config, etc.). Precedence when rules disagree: this file and workspace Clippy first, then [`.agents/skills/rust-ddd`](.agents/skills/rust-ddd/SKILL.md) inside `kernel`, then [`.agents/skills/rust-framework-style`](.agents/skills/rust-framework-style/SKILL.md) for module layout and rustfmt, then the best-practices skill. Prefer existing sibling patterns over introducing a second approach.

### Safety

- NEVER use `unsafe` unless strictly required. If unavoidable, document the safety invariants thoroughly.

### Error Handling

- Always handle errors explicitly via `Result` or `Option`; use standard `?` propagation.
- Do NOT use `.unwrap()` or `.expect()` outside of test modules.

### Ownership & Cloning

- MUST call `.clone()` explicitly on non-`Copy` types; avoid hidden or implicit clones.
- Clone only when a real copy is required. Borrow when the caller can lend the value. The rest of the style rules live in [.agents/skills/rust-ddd/references/style.md](.agents/skills/rust-ddd/references/style.md).

### Control Flow

- MUST use pattern matching exhaustively; avoid wildcard `_` fallbacks where explicit handling is safer.
- Prefer `if let` and `while let` for single-pattern matching.
- Use iterators and combinators over manual `for` / `while` loops when it reads more clearly. A long combinator chain, a chain in a `for` header, or `for_each` loses to a `for` loop.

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

Prefer tests that exercise real behavior through public APIs over private internals when that is practical. The former workspace HTTP/Postgres suite was removed; its scenarios are documented as an HTTP/procedure cookbook in [docs/integration-tests.md](docs/integration-tests.md).

For **live** multi-user API QA against a running `charter` binary (Compose Postgres, custom schemas, permission probes, follow-up fix PRs), invoke the [`qa-e2e`](.agents/skills/qa-e2e/SKILL.md) skill (`/qa-e2e`). That path is separate from `just ci`.

### What runs in CI

- Unit tests in `#[cfg(test)]` modules inside crates.
- Workspace integration tests under `tests/` when they use only a crate's public API (the `otel` propagation and recorder suite).
- Crate-local integration tests under `crates/*/tests/` when they need access unreachable from outside the crate (for example `crates/server/tests` telemetry with `AppState`). Prefer adjusting the public API over growing that set.
- `crates/server/tests` still uses Postgres (`TEST_DATABASE_URL` or testcontainers).

### Unit tests

Reach for a unit test for pure logic, parsers, state machines, and branches that are hard to hit through a public surface.

- Put them in a `mod tests` block at the bottom of the corresponding file.
- Gate with `#[cfg(test)]`.

### General

- `.unwrap()` and `.expect()` are acceptable inside test code.
- Prefer descriptive test names that state the behavior under test (e.g. `rejects_expired_token`).
