# CLI error reference

Don't worry if a `charter` command fails while you explore. Every failure carries a dotted error
code, a one-line summary, and, where there is something concrete to do, a numbered list of next
steps. The code also picks the process exit code, so a script may branch on the class of failure
without parsing text.

`Code` in `src/console/error.rs` defines them. The code string and the exit code are both
exhaustive `const fn` matches with no wildcard arm, so nobody can add a variant without
deciding both. A test asserts every variant has a row in this file.

The marketing-site overview of REST, CLI, and MCP shapes is
[Errors](https://charterapp.dev/docs/errors/).

## Reading an error

Failures print to stderr, never stdout, including under `--json`. A failed command produces no
result, so `charter ledger:list --json > out.json` leaves `out.json` empty rather than writing
an error object where a script expects a list. You should branch on the exit code instead.

The human form is an indented block with no color:

```
error[lookup.not_found]: no ledger entry starts with `ffff`
  next steps:
    1. List what exists with the matching `list` or `ls` command.
```

The first line is always `error[<code>]: <summary>`. Indented lines under it hold the
underlying cause: a driver message, a path, a constraint name. For a validation failure they
hold one line per field, in the form `field: message (code)`.

`--json` emits the same data as a single line, so a failure is one record in a log:

```json
{"error":{"code":"lookup.not_found","summary":"no ledger entry starts with `ffff`","detail":null,"fields":[],"next_steps":["List what exists with the matching `list` or `ls` command."],"exit_code":3}}
```

One `error` key, not the API's `{"errors": [...]}` array. A single invocation fails once, and
there is no HTTP status to report. `detail` stays `null` and `fields` and `next_steps` stay
`[]` when unset rather than disappearing, which is how the CLI's success shapes behave too.

`--json` is accepted on every Charter management command. That includes commands that emit no
JSON on success but can still fail.

## Exit codes

| Exit | Class | Meaning |
| --- | --- | --- |
| `0` | Success | The command did what you asked. |
| `1` | Generic | Something failed with no more specific classification. |
| `2` | Usage | A required argument is missing. Matches what clap exits with on a parse error. |
| `3` | Not found | A name or id matched nothing. |
| `4` | Conflict | Something already exists, or changed underneath the command. |
| `5` | Config | The environment or a config file is wrong. |
| `6` | Refused | A confirmation is required, or the command will not run here. |
| `7` | Cancelled | Someone cancelled at a prompt. |

Everything that fails exits non-zero, so `if charter ...; then` keeps working regardless of
which code you get.

Empty-list and invalid-subcommand messages that print to stderr and exit `0` are not structured
failures; they are soft notices, not rows in this catalog.

## Codes

### `args.*`

Usage mistakes the CLI can check before it does real work.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `args.confirmation_required` | 6 | A destructive command ran without `--yes`. Today that is `config:import --apply --prune`. | Re-run with `--yes` once you have read what it removes. |

### `config.*`

Config files.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `config.invalid_file` | 5 | A config path or file could not be used. That includes a YAML path (config is TOML only). | `charter config:export` writes a valid file you can diff against. |

### `db.*`

Database-backed uniqueness and similar write conflicts.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `db.conflict` | 4 | A unique name, email, or attachment already exists. | Choose another name, or view the existing record. |

### `registry.*`

Resources, fields, permissions, and other registry validation.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `registry.invalid` | 1 | A record failed validation. | Fix the fields listed. Under `--json` they arrive as a `fields` array when present. |
| `registry.not_found` | 3 | The registry has no such record. | List what exists with the matching `list` command. |
| `registry.bound` | 1 | A field definition is still bound to one or more resources; detach it first. | Detach the field from each resource, then retry. |

### `lookup.*`

A name, email or id on the command line that matched no record.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `lookup.not_found` | 3 | A name, email or id given on the command line matched no record. | The next step names the `list` command that shows what does exist. |

### `file.*`

The filesystem.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `file.not_found` | 3 | A file the command needs does not exist. | Check the path. |
| `file.exists` | 4 | A file the command would write already exists. The CLI never overwrites one silently. | Pass a different `--path`, or remove the file first. |
| `file.unreadable` | 1 | A file exists but could not be read. | Usually permissions. |
| `file.unwritable` | 1 | A file could not be written. | Usually permissions, or a missing parent directory. |

### `import.*`

TOML config import.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `import.parse_failed` | 1 | A config file could not be parsed as TOML. The message names the file. | Check the file is valid TOML. |
| `import.undeclared_resource` | 1 | A binding or permission names a resource or field the file does not declare. | Add the missing `[[fields]]` / `[[resources]]` entry, or drop the reference. |

### `prompt.*`

Interactive wizards.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `prompt.cancelled` | 7 | The person answering cancelled. | The CLI wrote nothing. |
| `prompt.input_ended` | 7 | Input ended before every question was answered, usually because a pipe ran dry or `--no-interaction` had no default. | Pass the arguments on the command line instead. `--json` never prompts. |
| `prompt.failed` | 1 | A prompt could not be run at all. | The detail carries the cause. |

### `runtime.*`

Everything else.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `runtime.serialization_failed` | 1 | Rendering output as JSON failed. | Rare. Worth reporting if you can reproduce it. |
| `runtime.internal` | 1 | Anything without a more specific code. | If you can reproduce it, please open an issue. Most failures should carry a better code than this. |
