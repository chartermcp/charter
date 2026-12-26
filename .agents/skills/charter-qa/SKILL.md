---
name: charter-qa
description: Runs a full-product Charter QA pass against the seeded 90-day dataset. Covers CLI, HTTP, MCP, OpenAPI, docs, auth, and the console, then writes REPORT.md. Use when the user asks to QA, audit, bug-hunt, deep-dive, or review Charter, including CLI commands, MCP tools, HTTP endpoints, OpenAPI, /docs, auth, or the console UI.
---

# Charter QA

Act as a QA engineer for the whole product. Launch Charter on the canonical seed, exercise every shipped surface, reproduce every candidate bug, and write `REPORT.md`. Leave application code unchanged unless the user later asks for fixes. Commit only when asked.

Treat this as local defensive QA on the developer's own app. Judge behavior against the live grants, the shipped docs, and the same operation on another surface.

## Setup

Confirm Postgres is up (`charter-postgres-1` on 5432). `.env` and `public/build` should already exist. Prefer `http://127.0.0.1:8000`. Record `CHARTER_*` flags from `.env` in the report, including signup, auth mode, reveal, and any disable switches.

The records seeder skips tables that already have rows. Reset to the canonical dataset:

```sh
docker compose up -d postgres
cargo run -- migrate:fresh -n
cargo run -- db:seed -n
cargo run -- serve
```

Use `charter …` only after `charter migrate:fresh -n` succeeds. A PATH `charter` binary can be an older CLI. Prefer `cargo run -- <command>` for the hunt.

Leave root `charter.toml` unimported. That file is a different factory schema, separate from the seeded `articles` / `products` / `customers` / `orders` / `tickets` set. Skip `config:import --apply`, `--prune`, console config import, MCP `config_import` with `apply`, and `charter new` in this checkout.

If `psql` is missing locally:

```sh
docker compose exec -T postgres psql -U pguser -d pgdb
```

Smoke-check `GET /up`, `/openapi.json`, `/docs`, `/login`, `/llms.txt`, and `cargo run -- list`. Expected seed counts: 5 resources, 40 fields, 3,642 records (`orders` is read-only), 182 users, 303 ledger rows.

Read [surfaces.md](surfaces.md) for the CLI commands, MCP tools, and HTTP routes to cover. Read `docs/mcp.md` and `docs/cli-errors.md` when probing those surfaces.

## Identities and tokens

Seeded token rows have no plaintext. Issue live tokens after seed:

```sh
cargo run -- tokens:create alex@chartermcp.com audit-admin
cargo run -- tokens:create test@example.com audit-user
```

Look up one seeded `editor` and one `viewer` email with `cargo run -- users:list`, then issue those tokens too. Store secrets in files outside the repo. Never paste a full token into `REPORT.md`; use a redacted prefix.

| Role | Email | Password |
|---|---|---|
| admin | `alex@chartermcp.com` | `password123` |
| user | `test@example.com` | `password` |
| other seeded users | look up after seed | `password123` |

`test@example.com` can get an API token and open `/account`. Console routes require the admin role. CLI and `mcp:stdio` run as a trusted local operator and need no token. `/mcp` uses the same Bearer tokens as `/v1`. The admin role unlocks MCP registry tools. Record access still comes from that role's grants.

Dump the live registry after seed. List commands print tables. `--json` is accepted everywhere and is the failure shape; success JSON is command-specific. Export the grants, bindings, `searchable` flags, and `one_of` rules:

```sh
cargo run -- config:export --path /tmp/charter-qa-registry.toml
```

`database/seeders/permissions.rs` randomizes field visibility, filters, and checks. Binding `searchable` flags and `one_of` rules are also seed-specific. Compare OpenAPI, `/docs`, console pickers, CLI output, and MCP tools against that export. Remove the temp file when the hunt ends.

## QA method

1. Inventory the live command list, `tools/list` for each MCP caller, and the HTTP route files in `src/routes/`.
2. Build a coverage matrix: surface × identity × happy path / refusal / edge. Mark each cell pass, fail, or skip.
3. Probe. Capture exact commands or requests, exit codes or status codes, and bodies.
4. Cross-check the same operation across CLI, console, `/v1`, and MCP.
5. Reproduce every candidate bug in a parent pass. Unreproduced suspicions go in the unconfirmed section or are dropped.
6. Write `REPORT.md`. A skip needs a reason.

Severity:

- **Critical** — authz leak, secret leak, data loss, or a write that another role can see or change when it must stay hidden
- **High** — a core flow is broken, or two surfaces disagree on the same grant or record
- **Medium** — wrong status, error shape, docs claim, CLI code, or tool schema
- **Low** — copy, layout, or polish that still lets the task finish

## Surfaces

- **CLI:** operator commands under `src/console/`. Human output, `--json`, dotted error codes from `docs/cli-errors.md`. CLI manages the registry; records are exercised over `/v1`, the console, and MCP.
- **JSON:API:** `/v1/{resource}` and `/v1/{resource}/{id}` (`src/routes/v1.rs`)
- **Auth/account:** `POST/DELETE /api/auth/token`, `POST /api/users`, `GET/PATCH /api/user`, `PUT /api/user/password` (`src/routes/api.rs`)
- **MCP HTTP:** `POST /mcp` with a Bearer token. Record tools follow `/v1` grants. Registry tools require the admin role.
- **MCP stdio:** `mcp:stdio` offers registry tools only. stdout is the protocol.
- **Spec/docs:** `/openapi.json`, `/openapi.yaml`, `/.well-known/api-catalog`, `/docs`, `/llms.txt`, `/llms-full.txt`, and `.md` twins
- **Session web:** login/register/logout, `/account`, CSRF, guest vs member vs admin
- **Console:** `src/routes/console.rs` — dashboard, resources/schema, records list/editor, fields, permissions, users/tokens, profile, ledger, config. Open Assistant far enough to confirm it loads or fails with a clear unavailable state.
- **License:** `license:status` and the console nag on the local seeded host

`POST /api/auth/token`, login, and signup are throttled at 10/minute. Budget those probes. Token-issue lockout probes should use bad credentials after the main hunt.

Use unique throwaway names for CLI/MCP/console writes that create resources, fields, roles, or users, such as `qa_cli_*`, `qa_mcp_*`, and `qa_console_*`. Soft-delete or disable those leftovers before finishing when the product allows it. Leave seeded resources, roles, and the admin user in place.

## Parallel review

After the server is up, launch six read/probe agents in parallel. Each must capture exact requests, status or exit codes, and bodies. They must not edit the repo, write `REPORT.md`, reseed, apply or prune config, or stop the server.

1. **OpenAPI, docs, and llms vs runtime** — paths, methods, schemas, query params, auth, read-only `orders`, error shapes, `/docs`, `/llms.txt`, `/llms-full.txt`, and Markdown twins vs live `/v1`. Flag spec or docs claims that fail at runtime, and any leak of hidden field values.
2. **HTTP API edge cases** — CRUD, filters, `_sort`, `_limit`/`_offset`, `fields`, rejected `include`, PUT vs PATCH, type mismatch, unknown fields, tokens, anonymous access, read-only writes, field grants, row filters, `/v1` vs `/api` Content-Type.
3. **Authz and cross-surface** — repeat key `/v1` calls as admin, editor, user, viewer, and unauthenticated. Read the same records through the console and MCP `list_records` / `get_record`. Compare grants after a CLI or console permission change. Frame this as local defensive QA.
4. **CLI** — `list`, inventory commands, `--json` success and failure, `resources:*`, `fields:*`, `roles:*`, `permissions:*`, `users:*`, `tokens:*`, `ledger:*`, `config:export --path` to a temp file, `config:import --path` preview, `mcp:instructions`, `license:status`. Run without a TTY. A missing argument must fail with `prompt.input_ended` or usage exit 2. Confirm ledger rows for CLI writes use source `cli`.
5. **MCP** — `/mcp` without a token is 401. `tools/list` as admin vs editor vs user. Record tools match that caller's `/v1` grants, including read-only `orders` and hidden fields. A non-admin calling a registry tool gets JSON-RPC `tool not found`. Stdio `tools/list` has registry tools and no record tools. MCP writes use source `mcp`. Revoke a throwaway token, then reuse it against `/mcp`.
6. **Console UI in the browser** — admin walk of every console page, record CRUD, search/pagination, relation pickers, write-only fields, JSON preview, users, tokens, ledger, config validate and export. Also member login, guest redirects, and Assistant load. Check desktop and a ~390px viewport on the record list and editor.

A parent pass then reproduces every candidate bug with the CLI, curl, MCP, or the browser.

## High-value probes

- OpenAPI documents generic resources; live grants are role-specific. Confirm docs, `/v1`, console, and MCP hide field values the caller cannot read.
- Compare OpenAPI enum arrays, `/docs/*/create` examples, and console enum pickers with live binding `one_of`, format, and date rules.
- `orders` is read-only: HTTP POST/PATCH/DELETE 403; OpenAPI omits write ops; MCP write tools omit `orders`.
- `include` is unsupported on `/v1`. MCP `list_records` refuses `fields`, `include`, `_sort`, `_limit`, `_offset`, `reveal`, and `reveal_sensitive` as filter keys.
- PUT omit of unreadable writable fields must preserve DB values. Console PATCH and MCP `update_record` keep hidden or omitted fields.
- Console search ORs readable searchable text fields. Confirm each live searchable field actually searches.
- Relation pickers show 100 recent readable rows, search the rest, keep the current foreign key, and label with a readable name.
- Member login after visiting `/console` vs direct `/login`.
- Signup when `CHARTER_ALLOW_SIGNUP=true`: `POST /api/users` and `/register`.
- Token revoke on CLI, `/api`, console, and account, then reuse on `/v1` and `/mcp`.
- Pagination: `_limit=0`, `_limit=1001`, `_offset=100001`, console `page` past last page, MCP `limit` outside 1–1000.
- Filter on unreadable, non-searchable, or sensitive fields. Sensitive fields allow only `is_null` / `is_not_null`.
- Soft-deleted record IDs on show/update/delete. Unique checks are live-row only.
- Console 403 for a member on both GET and mutating POSTs.
- CLI `--json` failures: stderr JSON with `error.code` and `exit_code`; stdout stays empty.
- `config:import --path <temp>` without `--apply` writes nothing. `--prune` without `--yes` is refused. Default export path is `charter.toml`; pass `--path` so the hunt does not collide with that file.
- MCP HTTP `tools/list` changes after a role or permission grant, on the next list.
- Sensitive values stay masked on `/v1`, console, and MCP unless reveal is requested and `CHARTER_REVEAL_SECRETS=true`.
- Ledger source: console, API, CLI, and MCP writes each record the matching source. HTTP registry writes that go through console handlers use `console`; MCP registry writes use `mcp`.

## Probe notes

- `/v1` writes: `Accept` and `Content-Type: application/vnd.api+json`. `/api` writes: `application/json`. `/mcp`: `Content-Type: application/json` and `Accept: application/json, text/event-stream`.
- MCP HTTP `tools/list` example is in `docs/mcp.md`. Send `MCP-Protocol-Version: 2025-06-18`.
- CLI failures print to stderr. Human form is `error[<code>]: <summary>`. `--json` failures are one object. `--json` never prompts. List commands still print tables on success.
- Console HTML embeds Inertia props in `<script data-page="app" type="application/json">`. Inertia XHR needs `X-Inertia` and `X-Inertia-Version`. Session mutations need `X-XSRF-TOKEN` from the cookie jar.
- `curl -X HEAD` can stall because HEAD advertises the GET `Content-Length` and sends no body. Use `curl -I`.
- A duplicate unique value can 201 if the original row was soft-deleted. Retest against a live row before calling uniqueness broken.
- Interactive CLI prompts need a TTY. Pass ids on `fields:attach` and similar commands. Mark the prompt path skipped when the hunt has no TTY.
- `mcp:stdio` prints status on stderr. Drive it with a short-lived JSON-RPC client, then stop it.
- Schema writes drop the registry cache. If a later surface still shows the old schema, wait up to `CHARTER_REGISTRY_TTL` seconds (default 30) before calling it a miss.

## REPORT.md

Write `REPORT.md` at the repo root using [report-template.md](report-template.md). Include setup, identities, the live permission snapshot, the coverage matrix, OpenAPI notes, CLI and MCP notes, a request catalog, confirmed findings with repro, console notes, and coverage gaps.

Stop the local server and any leftover `mcp:stdio` process after the audit unless a finding still needs a re-check.
