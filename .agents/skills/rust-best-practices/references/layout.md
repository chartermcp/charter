# Crate and file layout

Match the **file layout and rustfmt** of [laravel/rust-framework](https://github.com/laravel/rust-framework). Look at that repo's [`src/`](https://github.com/laravel/rust-framework/tree/0.x/src) and [`crates/`](https://github.com/laravel/rust-framework/tree/0.x/crates). Do not depend on `laravel-rust`, and do not copy its runtime.

Charter stays a workspace of product crates. Do not merge them into one `src/auth|db|queue` monolith, and do not depend on `laravel-rust`.

## Charter crates

Directories follow rust-framework where the name is honest:

- `crates/http` (package `charter-http`) — the HTTP server. The package is not named `http` because that name is the HTTP types crate, which `console` already uses.
- `crates/database` — Postgres, the registry, the ledger, jobs, and the `/v1` records service.
- `crates/kernel` — domain types, validation, and access tokens. Persistence, the registry, the job queue, and `/v1` live in `database`. This crate does not read the environment.
- `crates/csv` (package `charter-csv`) — CSV parse and validate. The package is not named `csv` because that name is the parser crate.
- `crates/mcp` — the MCP server.
- `crates/cli` — the command-line interface. rust-framework calls this role `console`; Charter's `console` crate is the admin UI, so the CLI keeps its name.
- `crates/console`, `crates/docs`, `crates/openapi`, `crates/otel` — one subsystem each.
- `crates/license` and `crates/license_signer` stay while the binary depends on `license`.

Do not add empty `cache`, `redis`, `reverb`, `search`, `notifications`, `workflow`, or `queue` crates. Jobs stay in `database` (`database::jobs`): the worker context holds `Database` and `Ledger`, and `v1` dispatches those jobs, so a separate `queue` crate would cycle.

## Modules

- One concern per module file. Name the file for that concern (`http`, `console`, `queue`), not a mix of handlers, models, and helpers.
- A directory's `mod.rs` declares child modules and re-exports the public items. The body of the primary type lives in a leaf file.
- A prelude is only for the public API of a library callers import in one line, the way `laravel::prelude` works. Do not add a prelude inside `kernel` or a subsystem crate. The Charter binary is not that library: `src/main.rs` and `src/env.rs` only load the env file and call `cli::run`. Product code stays in `crates/`.
- Integration tests that use only public items live in the workspace `tests/` directory. Leave `crates/*/tests` when a test needs crate-private state.

## Formatting

`rustfmt.toml` sets `max_width = 120`. Run `cargo fmt`. Do not hand-wrap to a narrower width, and do not add `#[rustfmt::skip]` for taste.

## Out of scope

Do not add product code under `pending-removal/`. That tree holds the parked `features/`, `charterapp.dev/`, and `license-server/` paths.
