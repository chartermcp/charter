---
name: rust-best-practices
description: "Apply this skill whenever writing, reviewing, or refactoring Rust code. This includes creating or modifying handlers, models/structs, migrations, validation, background tasks, services, and database queries. Triggers for query performance issues, caching strategies, authorization and security patterns, validation, error handling, async/task configuration, route/handler definitions, and architectural decisions. Also use for Rust code reviews and refactoring existing Rust code to follow best practices. Covers any task involving Rust backend code patterns."
license: MIT
metadata:
  author: adapted-from-laravel-boost
---

# Rust best practices

Best practices for Rust, organized as an index of rule files. Each rule file teaches what to do and why. For exact crate API syntax, verify with the crate's docs or `cargo doc`.

## Consistency first

Before applying any rule, check what the application already does. Rust offers several valid approaches. The best choice is the one the codebase already uses, even if another pattern would be better in theory. Inconsistency is worse than a suboptimal pattern.

Check sibling files and related handlers, models, or tests for established patterns. If one exists, follow it. Don't introduce a second way. These rules are defaults for when no pattern exists yet, not overrides.

## How to apply

1. Check the changed files, nearby code, project configuration (`Cargo.toml`, `.cargo/config.toml`), and relevant tests for established patterns. Deviate only for a correctness or security defect, and call the deviation out.
2. Map every affected concern to the rule index below. Read each mapped rule file before editing. Skip unrelated rule files.
3. Make the smallest coherent change. Keep the application's architecture and naming instead of introducing a second pattern for the same job.
4. Verify crate versions and APIs against the project's `Cargo.toml` and lockfile, or inspect the installed crates when docs are unavailable.
5. Run the narrowest relevant tests first (`cargo test --lib`, specific test names), then `cargo fmt` and `cargo clippy` when the change warrants them.
6. Re-read the diff against every mapped rule before finishing.

## Rule index

Cross-cutting changes often need more than one rule file.

| Concern | Read |
| --- | --- |
| Query count, eager loading equivalents, indexes, large datasets | [`rules/db-performance.md`](rules/db-performance.md) |
| Complex queries, aggregates, ordering | [`rules/queries.md`](rules/queries.md) |
| Structs, traits, ownership, relationships | [`rules/models.md`](rules/models.md) |
| Authentication, authorization, input safety, secrets | [`rules/security.md`](rules/security.md) |
| Validation and input parsing | [`rules/validation.md`](rules/validation.md) |
| Handlers, extractors, middleware, responses | [`rules/handlers.md`](rules/handlers.md) |
| Schema changes, columns, foreign keys, indexes | [`rules/migrations.md`](rules/migrations.md) |
| Background tasks, retries, channels, uniqueness | [`rules/async-tasks.md`](rules/async-tasks.md) |
| Cache lifetime, invalidation, locks | [`rules/caching.md`](rules/caching.md) |
| Outbound requests, retries, timeouts | [`rules/http-client.md`](rules/http-client.md) |
| Result, thiserror/anyhow, context, reporting | [`rules/error-handling.md`](rules/error-handling.md) |
| Events and notifications | [`rules/events.md`](rules/events.md) |
| Iterators, lazy evaluation, bulk operations | [`rules/collections.md`](rules/collections.md) |
| Environment values and application configuration | [`rules/config.md`](rules/config.md) |
| Tests: coverage, fixtures, mocks, assertions | the testing conventions in the project |
| Naming, helpers, file boundaries, Rust style | [`rules/style.md`](rules/style.md) |
| Services, traits, dependencies, application structure | [`rules/architecture.md`](rules/architecture.md) |

## Decision rules

- Prefer standard library and established crate features over new helpers or dependencies.
- Avoid speculative abstractions. Extract code when it creates a clear domain boundary, removes meaningful duplication, or makes behavior independently testable.
- Keep database access out of response rendering layers and prevent hidden N+1-style query patterns across handlers, resources, and background tasks.
- Prefer explicit `Result` propagation and ownership clarity over hidden side effects.
