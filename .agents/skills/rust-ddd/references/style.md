# Rust style (Charter)

Charter is a Cargo application workspace, not Chromium or Fuchsia. This is the
[Google Rust style guide](https://google.github.io/styleguide/rustguide.html)
as it applies here. It is not a copy of that page.

## Precedence

When rules disagree, use the first one that applies:

1. Workspace clippy in the root `Cargo.toml`, and `CLAUDE.md` where it is
   stricter (no `unwrap` / `expect` outside tests, exhaustive matches on enums
   this repo owns, `#[cfg(test)]` tests).
2. The dependency rule and layouts in [SKILL.md](../SKILL.md). Nested domain
   modules stay. Async ports stay.
3. This file.

`kernel` and `otel` are the library-shaped crates: API-design rules below bind
on their public items. `cli`, `server`, `console`, `docs`, and `mcp_server` are
application code: the same rules are a strong default, and a simpler signature
wins when flexibility is not needed.

## Formatting

`rustfmt.toml` at the repo root sets `max_width = 100`. Do not hand-format
around that, and do not use `#[rustfmt::skip]` for taste. Skip only for
deliberate alignment or generated code.

Rust 1.98's stable rustfmt still treats the other Google formatter options as
unstable, so they are not in `rustfmt.toml` (`cargo fmt` warns and ignores
them). Follow them by hand until this toolchain accepts them:

- One module per `use` (`imports_granularity = "Module"`): no `::` inside `{...}`
- Lower-case hex literals (`0xab`, not `0xAB`)
- Format macro matchers the way rustfmt would (`format_macro_matchers = true`)

## Imports

- No glob imports. Two exceptions: `use super::*` inside an inline module
  (including a `#[cfg(test)]` module in the same file), and `pub use submodule::*`
  to re-export a child from a non-leaf module.
- Import types and traits and use them unqualified (`Regex`, not `regex::Regex`),
  unless the name is ambiguous (`io::Error`).
- New code may qualify a free function with its module (`mem::take`) and may
  import a trait inside the function that uses it. Do not rewrite existing call
  sites only to match that.

## Modules

- Name a leaf file after its primary type: `resource_service.rs` for
  `ResourceService`. See [layout.md](layout.md).
- A non-leaf module holds `mod` declarations and re-exports, plus at most a
  little glue (a const, a short constructor). The body of the primary type
  does not live there.
- Do not split a crate into one-file libraries, and do not flatten a Cargo
  crate into a single directory, to match the Chromium layout rules.

### When you edit these files

These non-leaf modules still hold a large body next to child modules. On a
change that already touches one, move the primary type into a leaf file and
leave `mod` plus re-exports behind. Do not batch them into an unrelated edit.
Suggested order: kernel domain, then `mcp_server`, then one CLI command group.

- `crates/kernel/src/v1/resource/mod.rs` (`ResourceService`)
- `crates/kernel/src/registry_config/mod.rs`
- `crates/kernel/src/db/sqlite/mod.rs`
- `crates/kernel/src/db/queue/mod.rs`
- `crates/mcp_server/src/service/mod.rs` (`DatabaseService`)
- `crates/mcp_server/src/api/mod.rs`
- `crates/cli/src/commands/resources/mod.rs`
- `crates/cli/src/commands/permissions/mod.rs`
- `crates/cli/src/commands/fields/mod.rs`
- `crates/cli/src/commands/import/mod.rs`
- `crates/cli/src/excel/mod.rs`
- `crates/cli/src/commands/setup/mod.rs`
- `crates/cli/src/commands/webhooks/mod.rs`
- `crates/cli/src/commands/users/mod.rs`
- `crates/cli/src/commands/service_account/mod.rs`

`crates/kernel/src/csv_import/mod.rs` can stay. `SUPPORTED_FIELD_TYPES` is the
small glue exception.

## Ownership

- Borrow. Call `.clone()` only for a real copy, and write the call explicitly.
  Cloning an `Arc` or `Rc` is not a deep copy.
- Avoid `Rc` and `Arc` when a borrow or a unique owner is reasonable. Shared
  server and MCP state (`AppState`, `DatabaseService`) is the case where `Arc`
  stays: the alternative ownership is harder than the pointer.
- Accept the flexible reference: `&T` not `&Box<T>`, `&[T]` not `&Vec<T>`,
  `&str` not `&String`, `Option<&T>` not `&Option<T>`.
- In application code, return `Vec<T>` and accept `&[T]` when every caller
  would collect or already holds a vector. In `kernel`, prefer `impl Iterator`
  or `impl IntoIterator` when that avoids an allocation callers do not need.

## Errors, panics, and control flow

- `Option` when the failure is obvious (missing value, parse miss). `Result`
  when the caller must tell failure modes apart. `panic!` for a broken
  invariant, not for I/O.
- Outside tests, do not call `unwrap` or `expect`. Return `Result` or `Option`.
  Inside tests, prefer `expect` with a reason over `unwrap`.
- Match every variant of an enum this repo owns. Do not use `_` to skip a
  known variant. For a foreign `#[non_exhaustive]` enum, list the variants you
  handle and put the rest in `_`.
- Prefer `if let` over `is_some()` followed by `unwrap`.
- A short iterator chain is fine (`iter().any(...)`). A long chain, a chain in
  a `for` header, or `for_each` loses to a `for` loop. Assign a short chain to
  a named value before the loop when the name helps.
- Do not call `panic::catch_unwind`.
- Concatenate three or more strings with `format!` / `write!`, not `+`.

## Types and traits

- Newtype when the wrapper has its own meaning, its own methods, or stops two
  values of the same primitive from being swapped. A type alias is only a name.
- Named fields, not tuple structs, except a one-field newtype.
- `#[derive]` when it matches the manual impl.
- Implement the standard trait (`FromStr`, `From`, `Default`) instead of a
  custom method with the same behavior. Keep an inherent constructor
  (`parse`, `try_new`, `from_foo`) next to an important `From` / `FromStr`.
- Prefer `T: Trait` or `impl Trait` over `dyn Trait` in library signatures.
  `dyn` stays when the trait must be object-safe and stored (repository trait
  objects in the server).
- Define a trait to be generic over, or to return `impl Trait` / `dyn Trait`.
  Do not use a trait only to group methods. An extension trait ends in `Ext`.
- Getters: `foo()` for `&T` or a `Copy` value, `foo_mut()`, `set_foo()`,
  `take_foo()` to clear and return, `replace_foo()` to swap and return.
  `with_foo()` when the value sits behind a lock and the guard should not leak.
- If you implement `len`, implement `is_empty`.
- `bool` parameters are fine when the name is obvious (`json: bool`). Use an
  enum when the caller would otherwise need a comment to know what `true` means.
- Do not add `#[non_exhaustive]` across internal enums. This workspace is one
  codebase, and owned enums are matched exhaustively.
- `#[must_use]` on a new pure function in `kernel` whose return value is the
  whole point. `Result` is already `#[must_use]`. Do not mass-annotate.

## Docs, unsafe, and other

- `///` on public items: one line, three at most, including panics, errors, and
  ordering the signature does not show. `//!` is one or two sentences on the
  module. Skip a comment that restates the name.
- `unsafe` only when safe code cannot do the job. Isolate it, and start the
  comment with `SAFETY:`.
- No unstable features. No crate that runs code before `main` (for example `ctor`).
- Mark `const` only when the function can stay `const`.
- Operator overloads only for their mathematical or logical meaning.
- Do not read another crate's `#[doc(hidden)]` items.
- Add an explicit type on `let` when `.into()`, `.parse()`, or a long chain
  would otherwise hide it. Prefer the type on the binding over a turbofish.
