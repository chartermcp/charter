# `cli`

The `charter` command-line interface: clap argument definitions, dispatch to the
crate that implements each subcommand, and everything the CLI prints.

The binary at the workspace root is deliberately thin — it loads the env file,
calls `cli::run`, and turns the result into an exit code — so this crate's
wiring is testable without spawning a process.

## Errors

Every command returns `cli::Result<T>`, whose error is a `CliError` carrying
four things:

| Part | Purpose |
| --- | --- |
| `code` | A stable dotted identifier, e.g. `db.connect_failed`. Also picks the exit code. |
| `summary` | One line stating what failed. |
| `detail` | The underlying cause: a driver message, a path, a constraint name. Optional. |
| `fields` | One entry per failed field, for validation failures. Optional. |
| `next_steps` | Concrete remedies, in the order worth trying them. Optional. |

Failures print to **stderr**, never stdout — including under `--json`. A failed
command produces no result, so `charter resources ls --json > out.json` leaves
`out.json` empty rather than writing an error object where a script expects a
list. Branch on the exit code instead.

Human form is an indented block with no color, matching the rest of this CLI's
output:

```
error[db.connect_failed]: could not reach the database at localhost:5432/charter
  connection refused (os error 61)

  next steps:
    1. Check the database is running and accepting connections.
    2. Check DATABASE_URL names the right host, port and database.
    3. Run `charter health` to test the connection on its own.
```

`--json` emits the same data as one line, so a failure is one log record:

```json
{"error":{"code":"registry.invalid","summary":"invalid resource","detail":null,"fields":[{"field":"name","code":"not_lowercase","message":"must be lowercase; `P` is not"}],"next_steps":[],"exit_code":1}}
```

A single `error` key, not the API's `{"errors": [...]}` array: one invocation
fails once, and there is no HTTP status to report. Null and empty keys stay
present rather than being skipped, matching the success shapes.

### Codes and exit codes

The full list — every code, the exit code it maps to, when it fires and what to do about it —
is in [`docs/cli-errors.md`](../../docs/cli-errors.md). A test in `src/error.rs` asserts every
`Code` variant has a row there with its real exit code, so the two cannot drift.

Failure classes get distinct exit codes: `2` usage, `3` not found, `4` conflict, `5` config,
`6` refused, `7` cancelled, `1` everything else. `2` matches what clap exits with on a parse
error, so a mistyped flag and a missing argument agree.

## Output

`src/output.rs` is the single chokepoint. **stdout is the result** — the part a
script would pipe — and **stderr is everything else**: status, banners,
warnings, errors. That split also keeps `charter mcp`'s stdout a clean JSON-RPC
channel. A reader that has gone away (`charter export | head`) counts as done
rather than as an error.

`--json` is a global flag on `GlobalArgs`. Because the error printer runs
outside the clap parse — before it for the env file, after `Cli` is dropped for
everything else — `cli::wants_json()` resolves it from argv directly, the same
way `cli::peek_env_file()` does for `--env-file`.
