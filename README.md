# Charter

Charter is a CLI-first API runtime. One binary runs local development and production. You define your resources, their fields, and your validation rules, and Charter generates the REST API, an OpenAPI spec, human-readable docs, roles, and permissions from that one definition. There are no hand-written controllers and no endpoint boilerplate, so the schema and the docs can't drift apart. It works the same whether a person or an AI agent is driving it.

> **Status: 1.0.0-alpha.1.** This is the first public alpha. The config format, the REST and MCP surfaces and the CLI may still change before 1.0.0, and there is no compatibility promise until then. See [CHANGELOG.md](CHANGELOG.md).

## Getting started

You need a recent Rust toolchain. For local work, either Postgres (via Docker /
Compose) **or** SQLite is enough — every database-backed command defaults to
`sqlite:./charter.db` when `DATABASE_URL` is unset.

```sh
just install                      # fast local binary; just install-release for the small CI build
charter setup --yes               # .env (SQLite), compose.yaml, .gitignore
charter dev                       # seeds a local admin and prints a curl
# optional Postgres later:
# docker compose up -d
# set DATABASE_URL=postgres://… in .env to match compose.yaml
```

`charter setup` also prints the command that registers the MCP server with any agent CLI it finds on `PATH` (`claude`, `codex`, `gemini`). Run one of those, then ask the agent to build your API — or skip MCP and use the CLI / config import instead:

```sh
charter import config --path examples/config.yaml --apply
```

Credentials in the root `compose.yaml` (`pguser` / `pgpassword`) and in files written by `charter setup` (when you switch `.env` to the matching Postgres URL) are for local development only. Do not reuse them outside a laptop or CI sandbox.

## Features

### Automatic API

- Define resources through the CLI or a config file
- REST endpoints with full CRUD as soon as a resource exists
- Field types: string, text, number, boolean, datetime, timestamp, json, uuid, enum, relation
- Schema validation enforced per role
- OpenAPI spec generation, JSON and YAML

### Security

- **RBAC**: role-based access control with per-action permissions
- **Field-level security**: control which fields each role can see
- **Row-level security**: filter rows by user context
- **Auto-injection**: populate fields like `owner_id` from the request context
- **API key management**: hashed keys with optional expiration

### Resource management

- Resource definitions live in a dynamic registry
- Fields are reusable across resources
- Soft delete for data retention
- Enable or disable a resource without losing its data
- Import and export config as YAML or TOML; CSV and Excel import for record data
- Automatic database table creation

### Events and webhooks

- Lifecycle events: created, updated, replaced, deleted
- Change tracking with `before`/`after` on each event
- Actor on every event: `userId`, `role`
- Trace context when OpenTelemetry is enabled: `traceId`, `spanId`, `traceparent`
- Webhook subscriptions with wildcard matching (`*`, `posts.*`, `*.created`)
- Automatic retry with exponential backoff, honoring each webhook's `retryConfig`

### Background jobs

- A database-backed queue, embedded in `charter serve` / `charter dev` or run on its own with `charter work`
- Each job type has its own queue: `default`, `imports`, `webhooks`
- Retries with exponential backoff
- Row locking so a job never runs twice at once
- Built-in jobs for CSV/Excel import batches and webhook delivery

## Working with AI agents

Charter ships with an MCP server: `charter mcp` over stdio, or `/mcp` over HTTP from `charter serve` and `charter dev`. Connect Claude Code, Codex, Gemini CLI or Claude Desktop, describe the API you want in plain language, and the agent creates the resources and fields for you. Tool calls run as the role set in `CHARTER_MCP_ROLE`. The [MCP docs](https://charterapp.dev/docs/mcp/) list the 21 tools.

> You don't need an LLM to use Charter, though. Every schema operation the MCP server exposes (resources, fields, permissions, webhooks) is also available through the CLI, which adds user and key management. Records are read and written over REST or MCP. See the [CLI reference](https://charterapp.dev/docs/cli/).

## Documentation

Resource and field definitions generate an OpenAPI spec automatically, in JSON or YAML. Charter also serves human-readable docs at `/docs`. If you just want to understand one endpoint, that page is easier to read than the raw OpenAPI file.

## Website

The public marketing site and docs at [charterapp.dev](https://charterapp.dev)
live in [`sites/charterapp.dev/`](sites/charterapp.dev/) (separate Cargo package,
not a workspace member). Product API docs remain at the runtime `/docs` route
above. Local site work: `just site-dev` / `just site-verify` / `just site-deploy`.

## Observability

Charter has OpenTelemetry support built in. Every request gets a trace span tagged with its route, resource, action, role and error code, and Charter records request and database-query counts and durations, all without you adding any instrumentation. Set `CHARTER_OTEL_CAPTURE_SQL` to put the SQL text on query spans.

## Deployment

Charter is written in Rust and ships as a single static binary. Postgres is the production database; SQLite works for local `charter dev`. Everything else is configured through environment variables or flags. It runs well in a container but doesn't require one.

Release builds install from the Homebrew tap. Alpha and beta releases are published there too. The cask downloads the
size-optimized tarball from `downloads.charterapp.dev`, not from GitHub:

```sh
brew tap snaapi/charter
brew install --cask charter
```

Without Homebrew (set `CHARTER_VERSION=1.0.0-alpha.1` to pin a version):

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

Container image (prereleases only get their exact version tag; `latest` tracks stable releases):

```sh
docker pull ghcr.io/snaapi/charter:1.0.0-alpha.1
```

Release builds don't include the admin console; it's part of the separate `charter-pro` build.

## Further reading

- [CHANGELOG.md](CHANGELOG.md) — release notes
- [CONTRIBUTING.md](CONTRIBUTING.md) — DCO sign-off and the local `just ok` gate
- [SECURITY.md](SECURITY.md) — how to report vulnerabilities
- [docs/architecture.md](docs/architecture.md) — planes, bounded contexts, and DDD scope
- [docs/env-vars.md](docs/env-vars.md) — environment variables
- [docs/cli-errors.md](docs/cli-errors.md) — CLI error codes and exit statuses
- [docs/RELEASING.md](docs/RELEASING.md) — cutting a release
- [docs/integration-tests.md](docs/integration-tests.md) — former integration suite as HTTP requests and setup notes
