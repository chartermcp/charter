---
name: auditing-http-and-console
description: Runs a live Charter HTTP and console bug hunt against the seeded 90-day dataset, reviews OpenAPI and /v1 behavior, and writes REPORT.md. Use when the user asks to audit, bug-hunt, deep-dive, or review HTTP endpoints, OpenAPI, /docs, auth, or the console UI on a local Charter server.
---

# Auditing HTTP and Console

Launch Charter on the canonical seed, probe HTTP and the console, reproduce every candidate bug, and write `REPORT.md`. Do not change application code unless the user later asks for fixes. Do not commit unless asked.

## Setup

Confirm Postgres is up (`charter-postgres-1` on 5432). `.env` and `public/build` should already exist. Prefer `http://127.0.0.1:8000`.

The records seeder skips tables that already have rows. Reset to the canonical dataset:

```sh
docker compose up -d postgres
cargo run -- migrate:fresh -n
cargo run -- db:seed -n
cargo run -- serve
```

Use `charter …` only after `charter migrate:fresh -n` succeeds. A PATH `charter` binary can be an older CLI.

Do **not** import root `charter.toml`. That file is a different factory schema, not the seeded `articles` / `products` / `customers` / `orders` / `tickets` set.

If `psql` is missing locally:

```sh
docker compose exec -T postgres psql -U pguser -d pgdb
```

Smoke-check `GET /up`, `/openapi.json`, `/docs`, and `/login`. Expected seed counts: 5 resources, 40 fields, 3,642 records (`orders` is read-only), 182 users, 303 ledger rows.

## Identities and tokens

Seeded token rows have no plaintext. Issue live tokens after seed:

```sh
cargo run -- tokens:create alex@chartermcp.com audit-admin
cargo run -- tokens:create test@example.com audit-user
```

Look up one seeded `editor` and one `viewer` email, then issue those tokens too. Store secrets in files outside the repo. Never paste a full token into `REPORT.md`; use a redacted prefix.

| Role | Email | Password |
|---|---|---|
| admin | `alex@chartermcp.com` | `password123` |
| user | `test@example.com` | `password` |
| other seeded users | look up after seed | `password123` |

`test@example.com` can get an API token and open `/account`. Console routes require the admin role.

Dump the live permission matrix after seed. `database/seeders/permissions.rs` randomizes field visibility, filters, and checks. Binding `searchable` flags and `one_of` rules are also seed-specific. Compare OpenAPI/`/docs` against those live grants and bindings, not against a remembered matrix.

## Surfaces

- JSON:API: `/v1/{resource}` and `/v1/{resource}/{id}` (`src/routes/v1.rs`)
- Auth/account: `POST/DELETE /api/auth/token`, `POST /api/users`, `GET/PATCH /api/user`, `PUT /api/user/password` (`src/routes/api.rs`)
- Spec/docs: `/openapi.json`, `/openapi.yaml`, `/.well-known/api-catalog`, `/docs`
- Session web: login/register/logout, `/account`, CSRF, guest vs member vs admin
- Console: `src/routes/console.rs` — dashboard, resources/schema, records list/editor, fields, permissions, users/tokens, profile, ledger, config. Assistant only if it blocks console flows.

`POST /api/auth/token` is throttled at 10/minute. Budget token probes.

## Parallel review

After the server is up, launch four read/probe agents in parallel. Each must capture exact requests, status codes, and bodies. Do not let them edit the repo, write `REPORT.md`, reseed, or stop the server.

1. **OpenAPI vs runtime** — paths, methods, schemas, query params, auth, read-only `orders`, error shapes, docs pages vs live `/v1`. Flag spec claims that fail at runtime.
2. **HTTP API edge cases** — CRUD, filters, `_sort`, `_limit`/`_offset`, `fields`, rejected `include`, PUT vs PATCH, type mismatch, unknown fields, tokens, anonymous access, read-only writes, field grants, row filters.
3. **Authz matrix** — repeat key `/v1` calls as admin, editor, user, viewer, and unauthenticated. Compare console record UI with the same records over `/v1`. Frame this as local defensive QA on the developer's own app.
4. **Console UI in the browser** — admin walk of every console page, record CRUD, search/pagination, relation pickers, write-only fields, JSON preview, users, tokens, ledger, config validate. Also member login and guest redirects. Check desktop and a ~390px viewport on the record list and editor.

A parent pass then reproduces every candidate bug with curl or the browser. Unreproduced suspicions go in an unconfirmed section or are dropped.

## High-value probes

- OpenAPI documents generic resources; live grants are role-specific. Confirm docs/`/v1` do not leak hidden field values.
- Compare OpenAPI enum arrays and `/docs/*/create` examples with live binding `one_of`, format, and date rules.
- `orders` is read-only: POST/PATCH/DELETE should 403; OpenAPI should omit write ops.
- `include` is unsupported; confirm 400 and that docs match.
- PUT omit of unreadable writable fields must preserve DB values.
- Console PATCH must not strip hidden fields.
- Console search uses the first searchable field, else the first string/text field. Confirm that fallback is actually searchable.
- Console enum pickers vs binding `one_of`.
- Relation picker cap vs valid FKs outside that window.
- Member login after visiting `/console` vs direct `/login`.
- Signup when `CHARTER_ALLOW_SIGNUP=true`: `POST /api/users` and `/register`.
- Token revoke, then reuse.
- Pagination: `_limit=0`, `_limit=1001`, `_offset=100001`, console `page` past last page.
- Filter on unreadable or non-searchable fields.
- Soft-deleted record IDs on show/update/delete. Unique checks are live-row only.
- Console 403 for a member on both GET and mutating POSTs.
- `/v1` vs `/api` `Content-Type` handling.

## Probe notes

- `/v1` writes: `Accept` and `Content-Type: application/vnd.api+json`. `/api` writes: `application/json`.
- Console HTML embeds Inertia props in `<script data-page="app" type="application/json">`. Inertia XHR needs `X-Inertia` and `X-Inertia-Version`. Session mutations need `X-XSRF-TOKEN` from the cookie jar.
- `curl -X HEAD` can stall because HEAD advertises the GET `Content-Length` and sends no body. Use `curl -I`.
- A duplicate unique value can 201 if the original row was soft-deleted. Retest against a live row before calling uniqueness broken.

## REPORT.md

Write `REPORT.md` at the repo root using [report-template.md](report-template.md). Include setup, identities, the live permission snapshot, OpenAPI notes, a request catalog, confirmed findings with repro, console notes, and coverage gaps.

Stop the local server after the audit unless a finding still needs a re-check.
