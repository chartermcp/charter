# Live QA setup reference

Companion to the `qa-e2e` skill. Commands assume repo root.

## Binary

| Goal | Command |
| --- | --- |
| Fast local binary | `just build` → `target/fast/charter` |
| Install to `~/.cargo/bin` | `just install` |
| Size-optimized (CI-like) | `just build-release` |

Always invoke the binary you just built by absolute path during QA so PATH
cannot silently pick an older `charter`.

## Compose Postgres

Root [`compose.yaml`](../../../../compose.yaml) defines `postgres` (user
`pguser`, password `pgpassword`, DB `pgdb`, host port **`5432`**) plus
optional OTEL stack.

**Port collision:** `COMPOSE_PROJECT_NAME` isolates containers/volumes but
**not** the published host port. If anything already listens on `5432`,
`docker compose up -d postgres` fails. Reuse that instance instead of starting
a second one.

```bash
QA_DB="charter_qa_$(date +%s)"
# Reuse 5432 if up; otherwise start the repo Compose postgres service once.
if ! pg_isready -h 127.0.0.1 -p 5432 -U pguser 2>/dev/null; then
  docker compose -f compose.yaml up -d postgres
fi
# `up -d` returns before Postgres accepts connections — wait either way.
until pg_isready -h 127.0.0.1 -p 5432 -U pguser; do sleep 1; done
# Timestamped name → no collision with prior QA runs.
psql "postgres://pguser:pgpassword@127.0.0.1:5432/pgdb" \
  -c "CREATE DATABASE \"${QA_DB}\";"
export DATABASE_URL="postgres://pguser:pgpassword@127.0.0.1:5432/${QA_DB}"
```

Prefer host `psql` over `docker compose exec` so the same commands work when
reusing a Postgres Compose did not start. Drop `QA_DB` in teardown.

`charter setup --yes` can write `.env` + Compose for humans; for agent QA prefer
an explicit `DATABASE_URL` and port so you do not overwrite the user’s `.env`
without asking.

## Server

| Mode | When |
| --- | --- |
| `charter dev --port 3100 --reseed --no-watch --config .qa-e2e/schema.toml` | Default for QA — seeds operator; does not mirror into `./charter.toml` |
| `charter serve` | Only if you already have operators via `charter admin create` |

**Required flags for QA**

- `--no-watch` — without this, CLI/registry edits rewrite the config file
  (default `charter.toml`) and can delete data tables when the file is emptied.
- `--config .qa-e2e/schema.toml` — keep any accidental path references under
  the gitignored scratch dir (create an empty file before start).

Defaults:

- Listen: `http://127.0.0.1:3000` (`CHARTER_PORT` / `--port`)
- Health: `GET /healthz` → `200` body `ok`
- Dev admin email: `dev@local.host`
- `APP_ENV=production` refuses `dev`

Capture reseed output; it is shown once. Store under `.qa-e2e/` only (gitignored).

## Auth bootstrap (data plane)

Sign-up (JSON body):

```http
POST /api/auth/sign-up/email
Content-Type: application/json

{"name":"QA User","email":"qa-a@example.test","password":"correct-horse-battery-staple"}
```

Mint API key (session cookie from sign-up/sign-in):

```http
POST /api/auth/api-key
Content-Type: application/json

{"name":"qa"}
```

`meta.key` is the plaintext `crt_…` key (once). Prefer
`Authorization: Bearer <crt_ or paseto>` on `/v1`.

CLI equivalents:

```bash
"$BIN" users create --email qa-a@example.test --name 'QA A' --role reader --password '…'
"$BIN" api-keys create --email qa-a@example.test --label qa
```

## Control plane

`/registry/*` needs an **operator** (`admin_since`), not merely role name
`admin`. Dev-seeded `dev@local.host` is an operator. Use their `crt_` key or
session against registry routes while building schema if not using CLI.

## Scratch directory

```text
.qa-e2e/
  server.log
  findings.md
  schema.toml
  curl-*.txt
```

All gitignored. Safe to delete between runs.

## Docs and OpenAPI

Checked on every QA run (skill step 6). No auth for the public documents.
`?registry=true` needs an operator, same as `/registry/*`.

| Request | Auth | Notes |
| --- | --- | --- |
| `GET /docs` | none | HTML index of enabled resources |
| `GET /docs/{resource}` | none | Try-it page. 404 when the resource is disabled or unknown |
| `GET /docs/registry/resources` | none | Docs always include registry routes |
| `GET /openapi.json` | none | `application/json`, OpenAPI 3.1, no `/registry/` paths |
| `GET /openapi.yaml` | none | `text/yaml`, same paths as the JSON document |
| `GET /openapi.json?registry=true` | operator | 401 otherwise. Adds `/registry/` paths |

The docs pages and both OpenAPI documents are rebuilt from the live registry
on each request. Compare them to a live create and a live `GET ?include=`,
not only to a 200 status. `charter dev` mounts both. Leave
`CHARTER_DISABLE_DOCS` and `CHARTER_DISABLE_OPENAPI` unset. `charter serve
--no-docs` and `--no-openapi` unmount them, and that mode is not the QA
server.
