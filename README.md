# Charter

Charter is a CLI-first API runtime. One binary runs local development and production. You define your resources, their fields, and your validation rules, and Charter generates the REST API, an OpenAPI spec, human-readable docs, roles, and permissions from that one definition. There are no hand-written controllers and no endpoint boilerplate, so the schema and the docs can't drift apart. It works the same whether a person or an AI agent is driving it.

> **Status: 1.0.0-alpha.2.** This is a public alpha. The config format, the REST and MCP surfaces and the CLI may still change before 1.0.0, and there is no compatibility promise until then. See [CHANGELOG.md](CHANGELOG.md).

## Getting started

You need a recent Rust toolchain and Docker (for local Postgres). `charter setup`
writes a Compose Postgres `DATABASE_URL` and `compose.yaml`; `charter dev`
starts that Postgres service when it is not already up. Other database-backed
commands require `DATABASE_URL`.

```sh
just install                      # fast local binary; just install-release for the small CI build
charter setup --yes               # .env (Postgres URL), compose.yaml, .gitignore
charter dev                       # starts Compose Postgres if needed, seeds admin, prints a curl
```

`charter setup` also prints the command that registers the MCP server with any agent CLI it finds on `PATH` (`claude`, `codex`, `gemini`). Run one of those, then ask the agent to build your API. If you'd rather skip MCP, use the CLI or import a config file:

```sh
charter import config --path examples/config.toml --apply
```

Credentials in files written by `charter setup` (and in the root `compose.yaml` when you use that stack) are for local development only. Do not reuse them outside a laptop or CI sandbox.

## Features

### MCP server

- **Admin MCP:** `charter mcp` (stdio) and HTTP `/mcp` — schema tools plus record reads as `CHARTER_MCP_ROLE` (operator-gated on HTTP)
- **Resource MCP:** `charter mcp api` (stdio) and HTTP `/v1/mcp` — record CRUD as the user behind `CHARTER_API_KEY` / `--api-key` or a Bearer access token
- Connect Claude Code, Codex, Gemini CLI or Claude Desktop, describe the API you want, and the agent creates the resources, fields and permissions
- Admin tools manage resources, fields, permissions and webhooks, and look up users. Resource MCP exposes `get_record` / `list_records` / `create_record` / `update_record` / `delete_record` under that user's RBAC. The [MCP docs](https://charterapp.dev/docs/mcp/) list them all
- Tools that drop data, such as `delete_resource`, are marked destructive so clients that confirm before acting will ask first

> You don't need an LLM to use Charter. Every schema operation MCP exposes is also in the CLI, which adds user and key management and webhook updates. Records are written over REST or loaded from CSV and Excel; REST and MCP both read them. See the [CLI reference](https://charterapp.dev/docs/cli/).

### One definition, every interface

- Describe resources, fields, validation and permissions in one TOML file, or build them up from the CLI or MCP
- REST endpoints under `/v1/{resource}` as soon as a resource exists: list, get, create, replace (`PUT`), update (`PATCH`) and delete. Bodies and errors follow JSON:API
- An OpenAPI 3.1 spec at `/openapi.json` and `/openapi.yaml`, generated from the same definition, so it matches the API. `GET /.well-known/api-catalog` links to both
- Reference docs at `/docs`, with a try-it panel that sends real requests
- `/llms.txt` and `/llms-full.txt`: the same reference as Markdown for agents
- Each surface can be switched off with a flag or env var ([docs/env-vars.md](docs/env-vars.md))

### Roles and permissions

- A permission gives one role one action on one resource: `create`, `read`, `update`, `delete` or `import`
- **Field-level**: each permission lists the fields that role may read or write. Other fields are left out of responses, and writing them is rejected
- **Row-level**: filters limit a permission to matching rows, including rows tied to the caller (`claim: "id"` for "rows I own")
- **Server-set values**: `checks` fill fields such as `owner_id` from the caller or a constant on every write, overwriting what the client sent
- The same rules apply over REST, MCP and `include=`, since related records are checked like the parent
- Mark a resource read-only, or disable it, without losing its data

### Fields and validation

- Field types: string, text, number, boolean, datetime, timestamp, json, uuid, enum, relation
- Validation rules: `minLength`, `maxLength`, `integer`, `min`, `max`, `pattern`. Every failing field is reported in one response
- `required`, `unique` (a duplicate returns `409`), and default values
- Generated values: derive a field from another with `slug`, `lowercase`, `uppercase`, `trim`, `prefix` or `suffix`
- Relations: `many-to-one`, `one-to-one`, `one-to-many`, and `many-to-many`. Related records must exist when a relation is written; Charter provisions unique indexes, inverse foreign keys, and junction tables from the cardinality
- Define a field once and attach it to any number of resources, with `required`, `unique`, `sortable` and `searchable` set per resource
- Each resource gets its own database table when it is created. Sortable and searchable fields get an index
- Deletes are soft: a deleted record returns `404` but stays in the table

### Querying

- Filter with `?field__op=value`: `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `nin`, `is_null`, `is_not_null`, and on searchable text fields `like`, `ilike`, `contains`, `starts_with`, `ends_with`
- Sort with `_sort` on sortable fields; page with `_limit` (up to 1000) and `_offset`
- Choose attributes with `fields`, and sideload related records up to three levels deep with `include`
- Only fields the caller's role can read can be filtered, sorted or included

### Config as code

- `charter export` writes the live registry to TOML, so you can review and commit it
- `charter import config` checks the whole file before writing anything. A binding to an undeclared field or a permission on a missing resource is reported by name
- Without `--apply`, an import is a dry run that lists what would be created, updated or left unchanged
- Every CLI error prints a stable code and exits with a status for its category ([docs/cli-errors.md](docs/cli-errors.md)). `--json` makes output, errors included, machine-readable

### Data import

- `charter import csv` and `charter import excel` infer resources and fields from header rows or sheets. Add `--data` to load the rows too
- `POST /v1/{resource}/import` takes a CSV, either as a preview against the role's fields or as an import that validates every row before any is written
- Rows load in background batches, so a large file doesn't hold the request open

### Events and webhooks

- Every record change emits `{resource}.created`, `.updated`, `.replaced` or `.deleted`, with `before`/`after`, the actor (`userId`, `role`), and trace context (`traceId`, `spanId`, `traceparent`) when OpenTelemetry is on
- Subscribe with wildcard patterns: `*`, `posts.*`, `*.created`
- Per-webhook custom headers, and an optional field list that trims `before`/`after` to the fields you need
- Deliveries are background jobs with exponential backoff, tunable per webhook (`retry_config`: max attempts, initial and max delay, multiplier)
- Each request carries an `x-charter-event` header, plus a W3C `traceparent` when tracing is on
- Delivery refuses URLs that resolve to an internal address, and connects only to the address it checked

### Audit ledger

- Record writes and registry changes (resources, fields, permissions, webhooks, keys) go to an append-only ledger with the actor and `before`/`after`
- Admins read it at `/registry/ledger`

### Accounts and API keys

- Email and password sign-in with sessions; passwords are hashed with Argon2
- Requests can authenticate with a session, an API key, or a short-lived access token (15 minutes by default) minted from either
- API keys (`crt_…`) are shown once and stored only as a hash, with optional expiry and revocation
- Service accounts for machine callers, and admins for the registry
- Optional TLS and mutual TLS on the listener

### Background jobs

- A database-backed queue, embedded in `charter serve` / `charter dev` or run on its own with `charter work`
- Separate queues per job type: `default`, `imports`, `webhooks`
- Retries with exponential backoff. Jobs that run out of attempts are kept as failed jobs instead of being dropped
- Several workers can share a queue without running a job twice (`FOR UPDATE SKIP LOCKED`)
- Built-in jobs for CSV/Excel import batches and webhook delivery

## Website

The marketing site and docs at [charterapp.dev](https://charterapp.dev) live in
[`www/`](www/) (Laravel: accounts, annual Pro licenses via Cashier, docs, changelog).
[`sites/charterapp.dev/`](sites/charterapp.dev/) is the superseded Topcoat app, kept until
Laravel Cloud is pointed at `www/`. The docs for your own API are still served by the
runtime at `/docs`, as described above. For site work, use `just site-dev`
and `just site-verify`. See [`www/README.md`](www/README.md).

## Observability

Charter has OpenTelemetry support built in. Every request gets a trace span tagged with its route, resource, action, role and error code. Charter also records `charter.http.requests` / `charter.http.request.duration` and `charter.db.queries` / `charter.db.query.duration` (CSV import jobs add `csv.import.*`), all without you adding any instrumentation. Set `CHARTER_OTEL_CAPTURE_SQL` to put the SQL text on query spans. See [OpenTelemetry](https://charterapp.dev/docs/opentelemetry/) for the full metric table and local Compose setup.

## Deployment

Charter is written in Rust and ships as a single static binary. Postgres is the database for local development and production. Everything else is configured through environment variables or flags. It runs well in a container but doesn't require one.

Release builds install from the Homebrew tap, and alpha and beta releases are published there too. The cask downloads the size-optimized tarball from `downloads.charterapp.dev`, not from GitHub.

```sh
brew tap snaapi/charter
brew install --cask charter
```

Without Homebrew (set `CHARTER_VERSION=1.0.0-alpha.2` to pin a version):

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

Update that install in place with `charter upgrade`. Add a version (`charter upgrade 1.2.0`) to install that release instead of whatever `latest.json` currently points at. Homebrew installs stay on `brew upgrade --cask charter`.

Container image (prereleases only get their exact version tag; `latest` tracks stable releases):

```sh
docker pull ghcr.io/snaapi/charter:1.0.0-alpha.2
```

The admin console, organizations, invitations, and SSO turn on when a license key checks out. Without one, those routes stay off.

## Further reading

- [CHANGELOG.md](CHANGELOG.md) — release notes
- [CONTRIBUTING.md](CONTRIBUTING.md) — DCO sign-off and the local `just ok` gate
- [SECURITY.md](SECURITY.md) — how to report vulnerabilities
- [docs/architecture.md](docs/architecture.md) — planes, bounded contexts, and DDD scope
- [docs/env-vars.md](docs/env-vars.md) — environment variables
- [docs/cli-errors.md](docs/cli-errors.md) — CLI error codes and exit statuses
- [docs/RELEASING.md](docs/RELEASING.md) — cutting a release
- [docs/integration-tests.md](docs/integration-tests.md) — former integration suite as HTTP requests and setup notes
- [docs/acceptance-tests.md](docs/acceptance-tests.md) — end-to-end acceptance checklist for a running Charter
