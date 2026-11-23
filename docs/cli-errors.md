# CLI error reference

Don't worry if a `charter` command fails while you explore. Every failure carries a dotted error
code, a one-line summary, and, where there is something concrete to do, a numbered list of next
steps. The code also picks the process exit code, so a script may branch on the class of failure
without parsing text.

`Code` in `crates/cli/src/error.rs` defines them. The code string and the exit code are both
exhaustive `const fn` matches with no wildcard arm, so nobody can add a variant without
deciding both. A test asserts every variant has a row in this file.

The marketing-site overview of REST, CLI, and MCP shapes is
[Errors](https://charterapp.dev/docs/errors/).

## Reading an error

Failures print to stderr, never stdout, including under `--json`. A failed command produces no
result, so `charter resources ls --json > out.json` leaves `out.json` empty rather than writing
an error object where a script expects a list. You should branch on the exit code instead.

The human form is an indented block with no color:

```
error[db.connect_failed]: could not reach the database at localhost:5432/charter
  connection refused (os error 61)

  next steps:
    1. Check the database is running and accepting connections.
    2. Check DATABASE_URL names the right host, port and database.
    3. Run `charter health` to test the connection on its own.
```

The first line is always `error[<code>]: <summary>`. Indented lines under it hold the
underlying cause: a driver message, a path, a constraint name. For a validation failure they
hold one line per field, in the form `field: message (code)`.

`--json` emits the same data as a single line, so a failure is one record in a log:

```json
{"error":{"code":"db.connect_failed","summary":"could not reach the database at localhost:5432/charter","detail":"connection refused (os error 61)","fields":[],"next_steps":["Check the database is running and accepting connections."],"exit_code":1}}
```

One `error` key, not the API's `{"errors": [...]}` array. A single invocation fails once, and
there is no HTTP status to report. `detail` stays `null` and `fields` and `next_steps` stay
`[]` when unset rather than disappearing, which is how the CLI's success shapes behave too.

`--json` is global, so it works on every subcommand. That includes `serve` and `migrate`, which
emit no JSON on success but can still fail.

## Exit codes

| Exit | Class | Meaning |
| --- | --- | --- |
| `0` | Success | The command did what you asked. |
| `1` | Generic | Something failed with no more specific classification. |
| `2` | Usage | A required argument is missing. Matches what clap exits with on a parse error. |
| `3` | Not found | A name or id matched nothing. |
| `4` | Conflict | Something already exists, or changed underneath the command. |
| `5` | Config | The environment or a config file is wrong. |
| `6` | Refused | A confirmation is required, the command will not run here, or another installer owns this binary. |
| `7` | Cancelled | Someone cancelled at a prompt. |

Everything that fails exits non-zero, so `if charter ...; then` keeps working regardless of
which code you get.

## Codes

### `args.*`

Usage mistakes. The CLI checks these before it opens a database connection, so getting one
wrong costs nothing.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `args.missing_required` | 2 | A required argument is missing and the CLI has no way to ask for it, because `--json` never prompts and neither does a pipe. | Pass it on the command line, or re-run on a terminal to be prompted. |
| `args.confirmation_required` | 6 | A destructive command ran without `--yes`. That means `migrate --reset`; `delete` under `resources`, `fields` or `permissions`; `resources detach`; or `import config --prune`. | Re-run with `--yes` once you have read what it removes. |

### `config.*`

The environment and config files.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `config.missing_env` | 5 | A required environment variable is unset. | Add it to `.env`, or export it. |
| `config.invalid_env` | 5 | A variable is set to something that doesn't parse, e.g. a non-numeric port. | The message names the variable and the value it got. |
| `config.env_file_unreadable` | 5 | `--env-file` names a file the CLI cannot read. | Check the path. The implicit `./.env` is optional, so its absence is never an error. |
| `config.env_file_malformed` | 5 | An env-file line is not `KEY=VALUE`. Reported as `path:line`. | Fix that line. The parser skips blank lines and `#` comments, and accepts `export KEY=VALUE`. |
| `config.invalid_file` | 5 | A config file could not be read or parsed. That includes a missing file, a YAML path, and TOML that does not parse. | `charter export` writes a valid file you can diff against. |
| `config.invalid_tls` | 5 | `serve` TLS flags are incomplete, conflicting, or carry unparseable PEM (cert/key mismatch, bad CA, missing `--health-addr`, health address equal to the API bind). | The message names the flag and the reason. Fix the combination, or pass a path/PEM that parses. |

### `db.*`

Database failures. These codes are the dotted form of the API's own error strings
(`crates/server/src/handlers/metadata/error.rs`), so one constraint failure is recognisable
whether it surfaced over HTTP or here.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `db.connect_failed` | 1 | The CLI could not reach the database. The message names the server, with any credentials in `DATABASE_URL` stripped out first. | Start the database, check `DATABASE_URL`, then `charter health`. |
| `db.query_failed` | 1 | A query failed with no more specific classification. | The detail carries the driver's own message. |
| `db.migration_failed` | 1 | A schema migration failed partway, or `charter health --migrations` found one left in that state. | Read the detail. Migrations are re-runnable once you fix the cause. |
| `db.conflict` | 4 | A unique constraint rejected the write, usually because the name already exists. | Choose another name, or view the existing record. |
| `db.foreign_key_violation` | 1 | A reference points at a row that does not exist. | Create the referenced record first. |
| `db.missing_field` | 1 | A `NOT NULL` column came through empty. | The message names the column. |
| `db.check_violation` | 1 | A check constraint rejected the value. | The message names the constraint. |
| `db.reserved_prefix` | 1 | The name collides with Charter's reserved `metadata_` table namespace. | Pick a name outside that prefix. |
| `db.invalid_json_key` | 1 | A jsonb key or path is not addressable. | Usually a malformed field or filter path. |

### `registry.*`

Resources, fields and permissions.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `registry.invalid` | 1 | A record failed validation. Carries one `fields` entry per broken rule, each with its own field name and rule code. | Fix the fields listed. Under `--json` they arrive as a `fields` array. |
| `registry.not_found` | 3 | The registry has no such record. | List what exists with the matching `ls` command. |
| `registry.provisioning_incomplete` | 1 | Metadata committed but the table or index behind it did not. These steps are deliberately not transactional. | The error names two ways out. Re-run the idempotent command, or delete and retry. |
| `registry.concurrent_modification` | 4 | Something else changed or removed the record while the command ran. | Re-run to see the current state. |
| `registry.bound` | 1 | Field definition is still bound to one or more resources; detach it first. | Run `charter resources detach <resource> <field>` for each resource it's bound to, then retry. |

### `lookup.*`

A name, email or id on the command line that matched no record. Distinct from
`registry.not_found`, which comes back from the registry itself rather than from resolving an
argument.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `lookup.not_found` | 3 | A name, email or id given on the command line matched no record. | The next step names the `ls` command that shows what does exist. |

### `file.*`

The filesystem.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `file.not_found` | 3 | A file the command needs does not exist. | Check the path. |
| `file.exists` | 4 | A file the command would write already exists. The CLI never overwrites one silently. | Pass a different `--path`, or remove the file first. |
| `file.unreadable` | 1 | A file exists but could not be read. | Usually permissions. |
| `file.unwritable` | 1 | A file could not be written. | Usually permissions, or a missing parent directory. |
| `file.invalid_path` | 1 | A path is not valid UTF-8. | Rename the file. |

### `import.*`

CSV and spreadsheet import.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `import.parse_failed` | 1 | A CSV or spreadsheet could not be parsed. The message names the file. | Check the file is the format the subcommand expects. |
| `import.sheet_not_found` | 1 | The workbook has no sheet by that name. | The detail lists the sheets it does have. Pass one with `--sheet`. |
| `import.unusable_column` | 1 | A column's header or contents can't become a field, because the header holds no letters or digits, collides with a record's own columns, or maps to the same field as another column. Also fires when the file has no columns at all. | Rename the column in the file, or pass `--resource`. |
| `import.undeclared_resource` | 1 | A resource↔field binding names a field, or a permission names a resource, the file does not declare. | The detail lists each one. Add the missing `[[fields]]`/`[[resources]]` entry, or drop the reference. |
| `import.row_invalid` | 1 | Rows do not match the resource's fields, or the file has no data rows. | The detail names the offending rows. |
| `import.row_limit` | 1 | The file has more rows than one import accepts. | Split it into batches. |

### `auth.*`

Credentials. Both are rare, and the detail carries the cause from the underlying library.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `auth.hash_failed` | 1 | Password hashing failed. | Read the detail. Worth reporting if you can reproduce it. |

### `prompt.*`

Interactive wizards.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `prompt.cancelled` | 7 | The person answering cancelled. | The CLI wrote nothing. |
| `prompt.input_ended` | 7 | Input ended before every question was answered, usually because a pipe ran dry. | Pass the arguments on the command line instead. `--json` never prompts. |
| `prompt.failed` | 1 | A prompt could not be run at all. | The detail carries the cause. |

### `upgrade.*`

Replacing the running binary.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `upgrade.package_manager` | 6 | `charter upgrade` found a Homebrew-managed binary. Replacing that file would drift from the cask. | Run `brew upgrade --cask charter`. |

### `runtime.*`

Everything else.

| Code | Exit | Fires when | What to do |
| --- | --- | --- | --- |
| `runtime.production_refused` | 6 | `charter dev` ran against something that looks like a real deployment: `APP_ENV=production`, or a database with control-plane admins other than the dev admin. | Use `charter serve`, then `charter admin grant --email ...` to name an operator (`charter admin create` if the person has no user yet). If you are certain, `charter dev` takes `--force` to start anyway, or `--force --reseed` to also seed the dev admin into that database. |
| `runtime.serialization_failed` | 1 | Rendering output as JSON failed. | Rare. Worth reporting if you can reproduce it. |
| `runtime.internal` | 1 | Anything without a more specific code. | If you can reproduce it, please open an issue. Most failures should carry a better code than this. |
