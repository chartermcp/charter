Charter returns a machine-readable `code` on every failure so clients and scripts can branch without parsing free text.

## REST

Failed HTTP calls return a JSON:API-style document:

```json
{
  "errors": [
    {
      "status": "404",
      "code": "not_found",
      "title": "Not Found",
      "detail": "No posts record matched that id"
    }
  ]
}
```

| Code | Status | Meaning |
| --- | --- | --- |
| `unauthenticated` | 401 | No usable credential |
| `forbidden` | 403 | Authenticated but not allowed |
| `not_found` | 404 | No matching record, resource, or route |
| `bad_request` | 400 | The body or document is not usable |
| `invalid_json` | 400 | The body is not JSON |
| `invalid_query_param` | 400 | A query parameter is invalid, including a filter on a sensitive field other than `is_null` or `is_not_null` |
| `field_not_sortable` | 400 | `_sort` named a field that cannot be sorted, including a sensitive field |
| `field_not_searchable` | 400 | A filter used a field that cannot be searched |
| `conflict` | 409 | A unique field already holds the value, or `data.id` does not match the URL |
| `type_mismatch` | 409 | `data.type` does not match the resource |
| `required` | 422 | A required field is missing |
| `unknown_field` | 422 | The body named a field the resource does not have |
| `invalid_type` | 422 | A field value has the wrong type |
| `invalid_value` | 422 | A field value failed its validation rules, including writing `"••••••••"` to a sensitive field |
| `too_many_requests` | 429 | The caller exceeded the rate limit on login, register, token issue, signup, or a password change |

A field error includes `source.pointer`. A query error includes `source.parameter`. A missing or invalid `/v1` token gets `401` with `WWW-Authenticate: Bearer`. Login, register, token issue, signup, and password change are limited to 10 requests per minute. A throttled JSON request still returns a JSON:API error body.

## CLI

Don't worry if a `charter` command fails while you explore. Every failure carries a dotted error
code, a one-line summary, and, where there is something concrete to do, a numbered list of next
steps. The code also picks the process exit code, so a script may branch on the class of failure
without parsing text.

`Code` in `src/console/error.rs` defines them. The code string and the exit code are both
exhaustive `const fn` matches with no wildcard arm, so nobody can add a variant without
deciding both. A test asserts every variant has a row on this page.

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

## Codes and examples

Each entry lists when it fires, a command that can produce it, and a representative stderr
shape. Summaries and paths vary; the `error[<code>]` line and exit class stay stable.

### `args.*`

### `args.confirmation_required` — exit 6

Fires when a destructive command ran without `--yes`. Today that is
`config:import --apply --prune`.

```sh
charter config:import --path charter.toml --apply --prune
```

```
error[args.confirmation_required]: --prune deletes rows and drops their data tables. Pass --yes to confirm

  next steps:
    1. Re-run with `--yes` once you have read what it removes.
```

```json
{"error":{"code":"args.confirmation_required","summary":"--prune deletes rows and drops their data tables. Pass --yes to confirm","detail":null,"fields":[],"next_steps":["Re-run with `--yes` once you have read what it removes."],"exit_code":6}}
```

### `assistant.*`

### `assistant.unavailable` — exit 5

Fires when `charter assistant` cannot run: `CHARTER_DISABLE_AI` is set, an operator turned
Assistant off in the console, or no provider has a usable credential. The summary gives the reason.

```sh
CHARTER_DISABLE_AI=true charter assistant
```

```
error[assistant.unavailable]: Assistant is disabled by CHARTER_DISABLE_AI.

  next steps:
    1. Check the `CHARTER_*AI*` variables in `.env` and the Assistant settings in the console.
```

Without a usable credential, add a system key in the console's Assistant settings, or set a provider
API key in `.env`. When `CHARTER_AI_KEY_OVERRIDE` is on, stored keys are ignored and only `.env`
counts. Ollama counts once `OLLAMA_URL`, `OLLAMA_API_KEY`, or `AI_PROVIDER=ollama` is set, or an
Ollama key is saved.

### `config.*`

### `config.invalid_file` — exit 5

Fires when a config path or file could not be used. That includes a YAML path (config is TOML
only).

```sh
charter config:import --path schema.yaml
```

```
error[config.invalid_file]: schema.yaml is not supported. The config file is TOML

  next steps:
    1. `charter config:export` writes a valid TOML file you can diff against.
```

### `db.*`

### `db.connect_failed` — exit 5

Fires when the process cannot open the default database connection. The usual case is a
missing or invalid `.env` while `CHARTER_AUTO_MIGRATE` is still on, so even `charter help`
fails during boot before any command handler runs.

```sh
# with DATABASE_URL / DB_* unset or unusable
charter help
```

```
error[db.connect_failed]: couldn't acquire a connection to database `postgres`
  couldn't acquire a connection to database `postgres`: invalid configuration

  next steps:
    1. Check `DB_*` / `DATABASE_URL` in `.env` and that Postgres is reachable.
    2. Set `CHARTER_AUTO_MIGRATE=false` if you only need commands that skip the database.
```

```json
{"error":{"code":"db.connect_failed","summary":"couldn't acquire a connection to database `postgres`","detail":"couldn't acquire a connection to database `postgres`: invalid configuration","fields":[],"next_steps":["Check `DB_*` / `DATABASE_URL` in `.env` and that Postgres is reachable.","Set `CHARTER_AUTO_MIGRATE=false` if you only need commands that skip the database."],"exit_code":5}}
```

### `db.conflict` — exit 4

Fires when a unique name, email, or attachment already exists.

```sh
charter roles:create editor
charter roles:create editor
```

```
error[db.conflict]: role `editor` already exists

  next steps:
    1. Choose another name, or view the existing record.
```

Also seen for taken emails (`users:create`), duplicate resources (`resources:create`),
fields, permissions, and “already attached” field bindings.

### `registry.*`

### `registry.invalid` — exit 1

Fires when a record failed validation (name rules, email, password, content type, authz
filters, invalid times, and similar).

```sh
charter users:create 'Ada' not-an-email
```

```
error[registry.invalid]: Enter a valid email address

  next steps:
    1. Fix the fields listed.
```

Under `--json`, field-level failures can arrive as a `fields` array when present
(`name` / `message` / `code` per entry).

### `registry.not_found` — exit 3

Fires when the registry has no such record (for example a field that is not attached, or a
planned permission that disappeared mid-apply).

```
error[registry.not_found]: field `title` is not attached to resource `posts`

  next steps:
    1. List what exists with the matching `list` command.
```

### `registry.bound` — exit 1

Fires when a field definition is still bound to one or more resources; detach it first.

```
error[registry.bound]: field `title` is still bound to one or more resources

  next steps:
    1. Detach the field from each resource, then retry.
```

### `lookup.*`

### `lookup.not_found` — exit 3

Fires when a name, email, or id on the command line matched no record (ledger prefixes,
missing roles/resources/users, model-not-found, and similar).

```sh
charter ledger:view ffffffff
```

```
error[lookup.not_found]: no ledger entry starts with `ffffffff`

  next steps:
    1. List what exists with the matching `list` or `ls` command.
```

```json
{"error":{"code":"lookup.not_found","summary":"no ledger entry starts with `ffffffff`","detail":null,"fields":[],"next_steps":["List what exists with the matching `list` or `ls` command."],"exit_code":3}}
```

### `file.*`

### `file.not_found` — exit 3

Fires when a file the command needs does not exist.

```sh
charter config:import --path /tmp/missing-charter.toml
```

```
error[file.not_found]: could not read /tmp/missing-charter.toml: No such file or directory (os error 2)

  next steps:
    1. Check the path and permissions.
```

### `file.exists` — exit 4

Fires when a file the command would write already exists. The CLI never overwrites one
silently.

```sh
charter config:export --path charter.toml   # when charter.toml already exists
```

```
error[file.exists]: charter.toml already exists and will not be overwritten

  next steps:
    1. Pass a different `--path`, or remove the file first.
```

### `file.unreadable` — exit 1

Fires when a file exists but could not be read (usually permissions).

```
error[file.unreadable]: could not read /etc/charter.toml: Permission denied (os error 13)

  next steps:
    1. Check the path and permissions.
```

### `file.unwritable` — exit 1

Fires when a file could not be written (permissions, or a missing parent directory).

```
error[file.unwritable]: could not write /readonly/charter.toml: Permission denied (os error 13)

  next steps:
    1. Check permissions, or create the parent directory.
```

### `import.*`

### `import.parse_failed` — exit 1

Fires when a config file could not be parsed as TOML. The message names the file.

```sh
charter config:import --path broken.toml
```

```
error[import.parse_failed]: could not parse broken.toml: TOML parse error at line 1, column 1

  next steps:
    1. Check the file is valid TOML.
```

### `import.undeclared_resource` — exit 1

Fires when a binding or permission names a resource or field the file does not declare.

```
error[import.undeclared_resource]: unknown resource `pages` in permission for role `user`

  next steps:
    1. Add the missing `[[fields]]` / `[[resources]]` entry, or drop the reference.
```

### `prompt.*`

### `prompt.cancelled` — exit 7

Fires when the person answering cancelled (Ctrl+C / Escape at a prompt). The CLI wrote
nothing.

```
error[prompt.cancelled]: prompt cancelled

  next steps:
    1. The CLI wrote nothing.
```

### `prompt.input_ended` — exit 7

Fires when input ended before every question was answered, usually because a pipe ran dry or
`--no-interaction` had no default.

```sh
charter users:create --no-interaction
```

```
error[prompt.input_ended]: can't ask `Name of the user` without an interactive terminal; supply a default or command-line input

  next steps:
    1. Pass the arguments on the command line instead. `--json` never prompts.
```

### `prompt.failed` — exit 1

Fires when a prompt could not be run at all. The detail carries the cause.

```
error[prompt.failed]: invalid choice for `Which role?`: no options
  invalid choice for `Which role?`: no options
```

### `runtime.*`

### `runtime.serialization_failed` — exit 1

Fires when rendering output as JSON failed. Rare; worth reporting if you can reproduce it.

```
error[runtime.serialization_failed]: failed to serialize ledger entry
```

### `runtime.internal` — exit 1

Anything without a more specific code (including unexpected MCP startup failures).

```
error[runtime.internal]: could not start the MCP server: address already in use

  next steps:
    1. If you can reproduce it, please open an issue.
```

## Quick index

| Code | Exit | Example trigger |
| --- | --- | --- |
| `args.confirmation_required` | 6 | `config:import --apply --prune` without `--yes` |
| `assistant.unavailable` | 5 | Assistant is off, or has no usable credential |
| `config.invalid_file` | 5 | `--path schema.yaml` |
| `db.connect_failed` | 5 | Missing `.env` / unreachable Postgres on boot |
| `db.conflict` | 4 | Creating a role/resource/field/user that already exists |
| `registry.invalid` | 1 | Malformed email, bad slug, invalid time filter |
| `registry.not_found` | 3 | Field not attached to the named resource |
| `registry.bound` | 1 | Delete refused while bindings remain |
| `lookup.not_found` | 3 | `ledger:view ffffffff` |
| `file.not_found` | 3 | Import path that does not exist |
| `file.exists` | 4 | Export to an existing file |
| `file.unreadable` | 1 | Import path without read permission |
| `file.unwritable` | 1 | Export path without write permission |
| `import.parse_failed` | 1 | Invalid TOML in the config file |
| `import.undeclared_resource` | 1 | Permission names a resource missing from the file |
| `prompt.cancelled` | 7 | Ctrl+C at a prompt |
| `prompt.input_ended` | 7 | `--no-interaction` with missing args |
| `prompt.failed` | 1 | Prompt cannot run (empty choice set, I/O) |
| `runtime.serialization_failed` | 1 | JSON render failure |
| `runtime.internal` | 1 | Unclassified failure |

## MCP

A missing or invalid HTTP token gets the same `401` JSON:API body as `/v1`, with `WWW-Authenticate: Bearer`. A tool that is not offered to the caller fails as tool not found. A failed tool call returns the error text. A remote caller sees refusals and the application's own messages; other failures are logged and reported as a server error. Record permission behavior still follows the same roles as REST. See [MCP](/docs/mcp) and [Roles and permissions](/docs/roles-and-permissions).

## Next steps

- [REST API](/docs/rest-api)
- [MCP](/docs/mcp)
- [CLI](/docs/cli)
