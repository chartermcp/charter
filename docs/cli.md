Start the API with `charter` or `charter serve`. Management commands talk to the database named by `DATABASE_URL`. A `.env` in the current directory is loaded automatically. A variable already set in the shell wins over the same key in the file.

> [!INFO]
> For a guided first project, see the [Quickstart](/docs/quickstart). Runtime settings are on [Environment variables](/docs/environment-variables). Error codes are on [Errors](/docs/errors).

`charter list` prints every command. `charter help <command>` prints that command's arguments and flags.

## Global flags

These flags work on every command:

- `-v`, `--verbose` increases output detail. Repeat it as `-vv` or `-vvv`
- `-q`, `--quiet` shows errors only
- `-n`, `--no-interaction` uses prompt defaults and does not ask questions
- `-h`, `--help` prints help
- `-V`, `--version` prints the Charter version. This works on a fresh install, before Postgres is available

`--json` is a flag on Charter management commands, not a global flag. On failure it prints one JSON object on stderr. A few commands also print JSON on success: `ledger:list`, `ledger:view`, `license:status`, and `version`. `--json` never prompts.

## Environment

Management commands need a reachable Postgres at `DATABASE_URL`. Pending migrations run on boot unless `CHARTER_AUTO_MIGRATE=false`. `charter new`, `charter --version`, and `charter version` skip that boot step.

| Variable | Default | CLI effect |
| --- | --- | --- |
| `DATABASE_URL` | unset | Postgres URL for serve and management commands |
| `APP_KEY` | unset | Application key. Generate with `charter key:generate` |
| `CHARTER_AUTO_MIGRATE` | `true` | Run pending migrations when a command boots |
| `CHARTER_CONFIG_PATH` | `charter.toml` | Default file for `config:import` |
| `CHARTER_EXPORT_PATH` | `charter.toml` | Default file for `config:export` |
| `CHARTER_TOKEN_TTL` | `2592000` | Lifetime of tokens issued by `tokens:create`, in seconds |
| `CHARTER_LICENSE` | unset | Opaque license token. `charter new` fills a blank value |
| `CHARTER_WEBHOOK_SECRET` | unset | HMAC secret for outbound webhooks. `charter new` fills a blank value |
| `SERVER_HOST` | `127.0.0.1` | Bind address for `serve` |
| `SERVER_PORT` | `8000` | Bind port for `serve` |
| `SERVER_TLS_CERT` | unset | PEM file path or PEM text for the TLS certificate |
| `SERVER_TLS_KEY` | unset | PEM file path or PEM text for the TLS key. When unset, Charter reads the key from the cert file |
| `SERVER_TLS_CLIENT_CA` | unset | PEM file path or PEM text for the client CA. When set, clients must present a certificate signed by that CA |

The rest of the runtime settings are on [Environment variables](/docs/environment-variables).

## Serve

`charter` with no command is the same as `charter serve`. Both listen on plain HTTP at `127.0.0.1:8000` unless `SERVER_HOST`, `SERVER_PORT`, `--host`, or `--port` say otherwise.

```sh
charter serve --host 0.0.0.0 --port 8000
```

Pass `--tls-cert` to turn on TLS. Pass `--tls-key` for the private key, and `--tls-client-ca` to require a client certificate. The same settings are `SERVER_TLS_CERT`, `SERVER_TLS_KEY`, and `SERVER_TLS_CLIENT_CA`.

Each value is a PEM file path or PEM text. If you omit the key, Charter reads it from the cert file. The port then speaks HTTPS only. When a client CA is set, clients must present a certificate signed by that CA.

```sh
charter serve --host 0.0.0.0 --port 8443 \
  --tls-cert /etc/charter/tls/cert.pem \
  --tls-key /etc/charter/tls/key.pem
```

Leave TLS unset for plain HTTP. Do that when a reverse proxy or load balancer terminates TLS. See [TLS](/docs/tls).

Health is `GET /up`. Production deploys use `charter serve`. The release binary unpacks the HTML UI when the current directory has no `resources/views`, so `/docs`, `/login`, and `/console` work from any working directory. See [Deploy with Docker](/docs/docker).

## Project setup

`charter new [PATH]` prepares a directory. It asks before it writes `compose.yaml`, runs `git init`, copies `.env.example` to `.env`, fills blank `APP_KEY`, `CHARTER_LICENSE`, and `CHARTER_WEBHOOK_SECRET` values, and starts Postgres. `PATH` defaults to the current directory and is created when it does not exist.

```sh
charter new
charter new ./library
```

`charter key:generate` writes `APP_KEY` into `.env`. `--show` prints a key without changing the file. `--force` replaces an existing key.

`charter license:status` prints the host class, cached license result, and last check time. `--json` prints the same report as JSON.

`charter version` prints the Charter version, then looks up the newest GitHub Release. For a prerelease such as `1.0.0-rc.1`, that includes other prereleases. A stable binary such as `1.0.0` uses GitHub's latest stable release. If GitHub is unreachable, the command still prints the local version and exits 0. `--json` prints the same report as JSON. `charter --version` prints the local version and skips the GitHub lookup.

## Config

`charter config:import` reads TOML and previews the plan. It writes nothing until `--apply`. `--prune` also deletes resources, fields, bindings, and permissions that are missing from the file, and drops the data tables of deleted resources. `--apply --prune` also needs `--yes`.

`--path` overrides the file. Import falls back to `CHARTER_CONFIG_PATH`, then `charter.toml`. Export falls back to `CHARTER_EXPORT_PATH`, then `charter.toml`. YAML paths are refused. `config:export` will not replace a file that already exists.

After a prune that deletes resources, restart `charter serve` so routes match.

```sh
charter config:import --path ./charter.toml
charter config:import --path ./charter.toml --apply
charter config:import --apply --prune --yes
charter config:export --path ./charter.toml
```

The file format is on [Config file](/docs/config-file).

## Interactive commands

`charter resources`, `charter fields`, `charter roles`, `charter permissions`, `charter users`, `charter tokens`, and `charter ledger` open a subcommand menu when you omit the action. The same work is available as colon commands such as `resources:list`.

When a required argument is omitted, the command prompts. Destructive confirms default to no. `--no-interaction` and a non-interactive stdin use those defaults, or fail if a required value has no default.

## Resources

| Command | Arguments | What it does |
| --- | --- | --- |
| `resources:list` | | List live resources |
| `resources:create` | `[NAME] [ENABLED] [DESCRIPTION] [READ_ONLY] [ALLOW_ANONYMOUS_ACCESS]` | Create a resource |
| `resources:view` | `[ID]` | Show one resource |
| `resources:enable` | `[ID]` | Enable a resource |
| `resources:disable` | `[ID]` | Disable a resource |
| `resources:delete` | `[ID]` | Soft-delete a resource and drop its data table |

`ENABLED`, `READ_ONLY`, and `ALLOW_ANONYMOUS_ACCESS` are `true` or `false`. There is no `resources:update` command.

```sh
charter resources:create pages false 'Static pages' true true
```

## Fields

| Command | Arguments | What it does |
| --- | --- | --- |
| `fields:list` | | List live fields |
| `fields:create` | `[NAME] [CONTENT_TYPE] [DISPLAY_NAME] [DESCRIPTION]` | Create a field |
| `fields:view` | `[ID]` | Show one field and the resources it is attached to |
| `fields:update` | `[ID]` | Update a field. Remaining values are prompted |
| `fields:attach` | `[FIELD_ID] [RESOURCE_ID]` | Attach a field to a resource and set binding rules |
| `fields:delete` | `[ID]` | Soft-delete a field |

Content types are `string`, `text`, `number`, `boolean`, `datetime`, `timestamp`, `uuid`, `json`, `enum`, and `relation`. Pass `none` to leave the type unset. Enum and relation fields still prompt for values, the target resource, and `onDelete`. Non-relation fields also ask whether the field is sensitive. `fields:list` and `fields:view` show that flag. Unique, searchable, and sortable are refused on a sensitive field.

```sh
charter fields:create slug string Slug 'URL slug'
charter fields:attach <field-id> <resource-id>
```

## Roles

| Command | Arguments | What it does |
| --- | --- | --- |
| `roles:list` | | List roles |
| `roles:create` | `[NAME] [DESCRIPTION]` | Create a role |
| `roles:view` | `[ID]` | Show a role and its permissions |
| `roles:update` | `[ID]` | Rename a role or change its description |
| `roles:assign` | `[ROLE_ID] [USER_ID]` | Assign a role to a user |
| `roles:revoke` | `[ROLE_ID] [USER_ID]` | Revoke a role from a user |
| `roles:delete` | `[ID]` | Delete a role |

```sh
charter roles:create admin 'Site administrators'
charter roles:assign <role-id> <user-id>
```

## Permissions

| Command | Arguments | What it does |
| --- | --- | --- |
| `permissions:list` | `[RESOURCE_ID] [ROLE_ID]` | List permissions, optionally filtered |
| `permissions:create` | `[ROLE_ID] [RESOURCE_ID] [ACTION] [FIELDS] [FILTERS] [CHECKS] [DESCRIPTION]` | Grant a permission |
| `permissions:view` | `[ID]` | Show one permission |
| `permissions:update` | `[ID]` | Change fields, filters, checks, or description |
| `permissions:delete` | `[ID]` | Revoke a permission |

`ACTION` is `create`, `read`, `update`, or `delete`. `FIELDS` is a comma-separated list, or `[]` for none. `FILTERS` and `CHECKS` are JSON arrays.

```sh
charter permissions:create <role-id> <resource-id> read title,body
```

## Users

| Command | Arguments | What it does |
| --- | --- | --- |
| `users:list` | | List users |
| `users:create` | `[NAME] [EMAIL]` | Create a user. Password and roles are prompted |
| `users:view` | `[ID]` | Show a user and their roles |
| `users:update` | `[ID]` | Update name, email, password, and roles |

There is no `users:delete` command. How to add people is on [Adding users](/docs/invitations).

```sh
charter users:create 'Ada Lovelace' ada@example.com
```

## Tokens

| Command | Arguments | What it does |
| --- | --- | --- |
| `tokens:create` | `[EMAIL] [NAME]` | Issue an access token. The raw token is printed once |
| `tokens:list` | | List tokens, including revoked and expired ones |
| `tokens:revoke` | `[ID]` | Revoke a token immediately |

If `NAME` is omitted, the token is named `cli`. Tokens expire after `CHARTER_TOKEN_TTL` seconds.

```sh
charter tokens:create ada@example.com laptop
charter tokens:revoke <token-id>
```

Remote MCP and REST callers send the token as `Authorization: Bearer <token>`. See [MCP](/docs/mcp) and [REST API](/docs/rest-api).

## Webhooks

| Command | Arguments | What it does |
| --- | --- | --- |
| `webhooks:list` | | List webhooks |
| `webhooks:create` | `[NAME] [URL] [EVENTS]` | Create a webhook |
| `webhooks:view` | `[NAME]` | Show a webhook |
| `webhooks:update` | `[NAME]` | Update a webhook |
| `webhooks:delete` | `[NAME]` | Delete a webhook |
| `webhooks:enable` | `[NAME]` | Enable a webhook |
| `webhooks:disable` | `[NAME]` | Disable a webhook |
| `webhooks:deliveries` | `[NAME]` | List deliveries |
| `webhooks:delivery` | `[ID]` | Inspect a delivery |
| `webhooks:test` | `[NAME]` | Send a signed ping |
| `webhooks:retry` | `[ID]` | Retry a failed delivery |

See [Webhooks](/docs/webhooks).

## Ledger

| Command | Arguments | What it does |
| --- | --- | --- |
| `ledger:list` | | List entries, newest first |
| `ledger:view` | `[ID]` | Show one entry. `ID` may be a prefix |
| `ledger:history` | `[OBJECT]` | Show everything that happened to one record, oldest first |
| `ledger:summary` | | Summarize the busiest actions and actors |

`ledger:list` filters: `--action` (repeatable, `*` wildcards such as `role.*`), `--actor`, `--actor-role`, `--user`, `--object`, `--role`, `--resource`, `--source` (`cli`, `api`, or `mcp`), `--since`, `--until`, `--search`, `--limit` (default `50`), `--oldest`, and `-f` / `--follow`. `--json` prints a pretty array, or one object per line with `--follow`.

`ledger:history` takes `--limit` (default `100`). `OBJECT` looks like `role:editor`, `user:ada@example.com`, or an id. `ledger:summary` takes `--since` (default `7d`). Time values accept `30m`, `2h`, `7d`, `2w`, a date, or a timestamp.

```sh
charter ledger:list --action 'role.*' --since 7d
charter ledger:list --follow
charter ledger:history role:editor
charter ledger:summary --since 30d
```

## MCP

`charter mcp:stdio` serves the registry tools over stdin and stdout. stdout carries the protocol, so status goes to stderr. Start it from the project directory so it can read `.env`.

`charter mcp:instructions` prints the commands that register that stdio server with Claude Code, Codex, VS Code, and clients that read an `mcpServers` config. It uses the current executable path and working directory.

```sh
charter mcp:instructions
charter mcp:stdio
```

HTTP MCP is `/mcp` and needs an access token. See [MCP](/docs/mcp).

## Assistant

`charter assistant` opens the same read-only chat as `/console/assistant`. It needs an interactive terminal. See [Assistant](/docs/assistant).

```sh
charter assistant
```

## Other commands

The same binary also ships framework commands for migrations, cache, queues, the scheduler, and workflows. `migrate` applies pending schema changes. `queue:work` and `schedule:work` run background work. `inspire` prints a quote and is scheduled hourly.

```sh
charter list
charter help migrate
charter migrate
```

## Errors

Every Charter management failure prints a stable code such as `lookup.not_found`, and the process exits with a code for its category. Failures go to stderr, including under `--json`.

| Exit | Class |
| --- | --- |
| `0` | Success |
| `1` | Generic |
| `2` | Usage |
| `3` | Not found |
| `4` | Conflict |
| `5` | Config |
| `6` | Refused |
| `7` | Cancelled |

The human and JSON shapes are on [Errors](/docs/errors).

## Next steps

- [TLS](/docs/tls)
- [Assistant](/docs/assistant)
- [Adding users](/docs/invitations)
- [MCP](/docs/mcp)
- [Errors](/docs/errors)
