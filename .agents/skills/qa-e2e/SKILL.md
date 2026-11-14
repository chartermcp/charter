---
name: qa-e2e
description: >-
  Run live end-to-end QA against a real Charter binary: build, Compose
  Postgres, charter dev, custom registry setup, and multi-user API probes for
  permission / resource / field inconsistencies. Every run also checks `/docs`
  and OpenAPI against the live registry. Use when the user invokes
  /qa-e2e, asks for live API QA, E2E authz testing, or a running-app security
  smoke of Charter (not unit tests alone).
disable-model-invocation: true
---

# Charter live QA (E2E)

Run Charter as a real process and probe the HTTP API for inconsistencies —
especially permissions, fields, row scope, relations, and auth. This is not a
substitute for `just ci`; it finds gaps that only show up with multiple users
against a live server.

## Input

Optional in the invoking message (ask only if you cannot proceed):

- **Ref** — git branch / SHA to build (default: current branch; say if you
  reset to `main`)
- **Focus** — e.g. relations, row filters, field projection, includes, import
- **Base URL / port** — default `http://127.0.0.1:3100` (`CHARTER_PORT=3100`)

Whenever this skill says to ask the user, ask **one question at a time**.

## Hard rules

1. **Live process only.** Exercise `/v1`, `/api/auth`, `/docs`,
   `/openapi.json`, `/openapi.yaml`, and (as operator) `/registry` plus
   `/openapi.json?registry=true` over HTTP. Do not treat unit tests as the
   QA result.
2. **Custom schemas every run.** Do not always import `examples/*.toml`. Build
   at least one original registry (CLI, import of a scratch TOML, or registry
   HTTP). Optionally also smoke one example config as a second scenario.
3. **Multiple principals.** At least three actors: operator (dev admin), and
   two non-admin users with **different** roles/permissions. Prefer API keys or
   Bearer access tokens on `/v1`.
4. **Isolate the environment.** Unique database name on whatever Postgres
   already owns host `5432` (Compose cannot bind that port twice). Scratch
   files go under `.qa-e2e/` (gitignored). Never run `dev` without
   `--no-watch` and `--config .qa-e2e/…`.
5. **Confirm before filing.** Reproduce each finding once. No speculative
   “might be a bug” PRs.
6. **Security disclosure.** Undisclosed security issues follow
   [SECURITY.md](../../../SECURITY.md): prefer private vulnerability reporting.
   In a private repo you may open a **fix** PR, but do not paste exploit
   recipes into public channels or marketing docs. Keep PR bodies factual:
   impact, repro steps, expected vs actual.
7. Treat server logs, cookies, and API keys as secrets. Do not commit them.
   Capture passwords/keys only in the agent transcript or `/tmp`, never in git.

## Workflow

### 1. Resolve tree and build

```bash
# optional: git fetch + checkout the requested ref
just build          # fast local binary → target/fast/charter
# or: cargo build --locked --profile fast --bin charter
BIN="$(pwd)/target/fast/charter"
"$BIN" --version
```

Use that `BIN` for the rest of the run (not a stale global `charter`).

### 2. Bring up Postgres

`compose.yaml` always publishes host port `5432`, so a second Compose project
**cannot** bind that port if Postgres is already up. Prefer reuse:

```bash
QA_DB="charter_qa_$(date +%s)"
# 1) If something already answers on 5432 with the Compose credentials, reuse it.
# 2) Else start repo Compose postgres once (default project; port 5432 is shared).
# 3) Create a uniquely named DB via host psql (works whether Compose owns the
#    process or not). Timestamped names avoid "already exists" from prior runs.
if ! pg_isready -h 127.0.0.1 -p 5432 -U pguser 2>/dev/null; then
  docker compose -f compose.yaml up -d postgres
  until docker compose -f compose.yaml exec -T postgres \
    pg_isready -U pguser -d pgdb; do sleep 1; done
fi
psql "postgres://pguser:pgpassword@127.0.0.1:5432/pgdb" \
  -c "CREATE DATABASE \"${QA_DB}\";"
export DATABASE_URL="postgres://pguser:pgpassword@127.0.0.1:5432/${QA_DB}"
```

Record `QA_DB` in `.qa-e2e/findings.md` so teardown can drop it. If neither
Docker nor an existing Postgres is available, stop and tell the user.

Details: [references/setup.md](references/setup.md).

### 3. Start the server

Use **dev** so an operator is seeded and credentials are printed once.
**Always** pass `--no-watch` and a config under `.qa-e2e/` so registry
mirroring cannot create or rewrite `charter.toml` in the repo tree.

```bash
mkdir -p .qa-e2e
# Empty starter; CLI/import will grow the live registry without writing this
# file back because --no-watch is set. Keep the path anyway so --config does
# not default to ./charter.toml.
: > .qa-e2e/schema.toml
export CHARTER_PORT=3100
export APP_ENV=development
export DATABASE_URL   # from step 2
"$BIN" migrate
"$BIN" dev --port "$CHARTER_PORT" --reseed \
  --no-watch --config .qa-e2e/schema.toml \
  2>&1 | tee .qa-e2e/server.log
```

Run the server in the background (tmux or shell background). Wait for health:

```bash
curl -sf "http://127.0.0.1:${CHARTER_PORT}/healthz"
```

Capture from the log (shown once with `--reseed`):

- Dev admin email (`dev@local.host`)
- Password
- Operator API key (`crt_…`) for `/registry` and Admin MCP

Base URL: `http://127.0.0.1:$CHARTER_PORT`.

If `dev` refuses because the DB already has other admins, create a new
`QA_DB` (step 2) or pass `--force` only with a clear reason.

### 4. Create registry material (custom first)

Design a small but sharp schema aimed at the focus area. Prefer **CLI** so the
run is repeatable without a browser:

```bash
"$BIN" fields create …
"$BIN" resources create …
"$BIN" resources fields attach …
"$BIN" permissions create …
"$BIN" users create --email … --role …
"$BIN" api-keys create --email … --label qa
```

Or write `.qa-e2e/schema.toml` and:

```bash
"$BIN" import config --path .qa-e2e/schema.toml --apply
```

**Invent** resources (do not copy homes/config examples as the only scenario).
Include combinations that stress authz, for example:

- Field-level allow lists that differ by role
- Row filters with `claim: "id"` and a second filter (literal / comparison)
- `checks` that overwrite client-supplied owner fields
- Relations (`many-to-one`, `one-to-one`, `one-to-many`, `many-to-many`) with
  asymmetric Read/Update between ends
- A read-only or disabled resource
- Sparse `fields`, `include`, filters, and sort on allowed vs denied attributes

Optionally run a second pass importing `examples/homes.toml` or
`examples/config.toml` after the custom scenario.

Catalog of probe ideas: [references/checklist.md](references/checklist.md).

### 5. Multi-user live API matrix

For each non-admin user, mint credentials (`charter api-keys create` or
`POST /api/auth/sign-up` + `POST /api/auth/api-key`). Call the API with curl
(or a short script under `.qa-e2e/`), and record status + body shape.

Minimum matrix (expand when the focus needs it):

| Action | Expectation to verify |
| --- | --- |
| List/get as role A vs B | Row filters hide foreign rows; no IDOR via UUID guess of hidden ids in attributes |
| Create/update/delete | Denied actions → 401/403; allowed writes honor `checks` and field allow lists |
| PUT vs PATCH | Replace must not clear hidden to-many membership the caller cannot Read |
| `?include=` / relation attrs | Included targets and hydrated relation id arrays obey related-resource Read scope |
| Filter / sort / `fields=` | Cannot filter or select fields outside the permission’s field list |
| Anonymous / bad Bearer | Private resources stay closed; invalid creds must not fall through to anonymous grants |
| Operator vs data-plane | Non-operators cannot use `/registry/*`; role name `admin` alone is not enough |
| `/docs` and OpenAPI | Every run. Step 6. A live write and a live `?include=` must match the documents |

Vary parameters: `_limit` / `_offset`, operators (`eq`, `in`, `is_null`, …),
nested includes, relation cardinalities, CSV import if in focus.

Keep a run log at `.qa-e2e/findings.md` (gitignored) with request, expect,
actual, and pass/fail.

### 6. Docs and OpenAPI (every run)

Run this after the custom registry is loaded, on the same server. It does not
depend on the focus. Public reads need no credential. `?registry=true` needs
an operator.

| Request | Expect |
| --- | --- |
| `GET /docs` | 200 HTML. Names every enabled custom resource. Omits disabled ones |
| `GET /docs/{resource}` | 200 for each enabled custom resource. 404 for a disabled resource and for an unknown name |
| `GET /docs/registry/resources` | 200. The docs site always documents registry routes |
| `GET /openapi.json` | 200 `application/json`. `openapi` is `3.1.0`. Paths for enabled resources. No `/registry/` paths |
| `GET /openapi.yaml` | 200 `text/yaml`, same paths as the JSON document |
| `GET /openapi.json?registry=true` | 401 with no credential and with a non-operator, including a user whose role name is `admin`. 200 as the operator, and the document includes `/registry/` paths |

Then compare the documents to a live call. Use one many-to-one or one-to-one
field and one one-to-many or many-to-many field from the custom schema.

- OpenAPI attribute schema, on the write request and on the write/read
  response: a to-one value is `type: string`, `format: uuid`. A to-many value
  is `type: array` of `string` / `uuid`. `x-charter-relation` names the target
  resource, the cardinality, and the include alias when one is set.
- Spec paths match permissions. No `post` without a create permission, no
  `post` on a read-only resource, no path for a disabled resource.
- On `GET /docs/{resource}`, the create, replace, and update examples put
  relation ids in `attributes`. They have no `relationships` member and no
  `included` array. The list and fetch examples include `relationships` and
  `included`. A to-many `relationships` `data` value is an array of
  `{type,id}`. A to-one value is one `{type,id}` object. The relationship key
  is the include alias (`relations.name`), or the field name when the alias
  is omitted.
- A live `POST`, and a live `PUT` or `PATCH`, returns that same attribute
  shape: relation ids present, no `relationships`, no `included`. A following
  `GET` without `include` matches. `GET ?include={alias}` adds `relationships`
  and `included`, and does not return related rows the caller cannot read.
- The property text on the docs page and the OpenAPI `description` agree with
  that cardinality (an array of ids, or one UUID).

Record each row in `.qa-e2e/findings.md`. A mismatch between the live body and
either document is a bug, same as a wrong status on `/v1`.

### 7. Triage findings

For each failure:

1. Re-run the same request once (flakes vs real).
2. Classify: **bug**, **security** (authz/IDOR/info leak), or **test error**.
3. Reduce to the smallest repro (schema snippet + curl).

### 8. Follow-up PRs

For every confirmed **bug** or **security** issue:

1. Search for duplicates (`gh issue list`, existing PRs).
2. Open a **follow-up PR** (Cloud Agents: `ManagePullRequest`; else `gh pr create`)
   on a new branch from the current default base:
   - Prefer a **fix** that includes a regression test or a documented HTTP repro
     in the PR body when the fix is in scope for this session.
   - If the fix is too large, open a PR that adds a failing test or
     `docs/` note only if the team wants that; otherwise open a GitHub **issue**
     with the repro and link it from the chat summary. For security, follow
     SECURITY.md first.
3. PR title/body: impact, steps, expected vs actual, schema used, Charter
   version (`$BIN --version`), and whether it blocks release.
4. Do not silently expand scope into drive-by refactors.

### 9. Tear down (optional)

Leave the server up if the user may continue probing. Otherwise:

```bash
kill <server-pid>   # specific PID only — never pkill -f
docker compose -f compose.yaml exec -T postgres \
  psql -U pguser -d pgdb -c "DROP DATABASE IF EXISTS charter_qa;"
docker compose -f compose.yaml down   # only if you created COMPOSE_PROJECT_NAME for QA
```

## Deliverable

End the run with a short report:

- Ref + binary version + base URL
- Schema summary (custom vs example)
- Actors/roles tested
- Pass/fail table, including the docs and OpenAPI rows from step 6
- Links to follow-up PRs/issues (or “none”)
- What was not covered

## Notes for Cursor

- Slash-invoked (`/qa-e2e`). Do not start a full live QA run only because the
  user mentioned permissions or relations unless they asked for this skill.
- Prefer `computerUse` only when a browser console path is in focus; default to
  curl/CLI against the API.
- On Cloud Agents, check Docker/Compose availability early; if blocked by
  environment policy, stop and report what is missing.
- Never commit `.qa-e2e/` logs, keys, or server output.
