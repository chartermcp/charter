# Acceptance tests

Use this file to verify, end to end, that a running Charter build behaves the way the product ships. The audience is a QA person or an agent following the live QA skill (`.agents/skills/qa-e2e/SKILL.md`). Each case is something you can run against a binary, an HTTP listener, or a Model Context Protocol (MCP) session and mark pass or fail.

This is the acceptance bible. [Integration test cookbook](integration-tests.md) keeps the older scenario notes from the removed Rust harness. Where a case below says "cookbook", the steps and the expected shape are already written there. Do not treat unit tests, in-process Tower routers, or migration-table internals as acceptance. Those stay in the cookbook under "Non-HTTP".

Do not automate this file into CI as part of reading it. A later live QA pass runs the cases against a real `charter` process.

## Contents

- [How to run a pass](#how-to-run-a-pass)
- [Shared setup and fixtures](#shared-setup-and-fixtures)
- [Environment and configuration](#environment-and-configuration)
- [CLI](#cli)
- [HTTP health and bootstrap](#http-health-and-bootstrap)
- [HTTP auth plane](#http-auth-plane)
- [HTTP data plane](#http-data-plane)
- [HTTP relations](#http-relations)
- [HTTP registry and control plane](#http-registry-and-control-plane)
- [HTTP docs and discovery](#http-docs-and-discovery)
- [HTTP realtime](#http-realtime)
- [Permissions and RBAC](#permissions-and-rbac)
- [MCP Admin](#mcp-admin)
- [MCP Resource](#mcp-resource)
- [Licensed surfaces](#licensed-surfaces)
- [Webhooks and background work](#webhooks-and-background-work)
- [Cross-cutting](#cross-cutting)
- [Intentional gaps](#intentional-gaps)

## How to run a pass

### Build and run

From the repository root:

```sh
just build
export CHARTER=target/fast/charter
"$CHARTER" --version
```

`just build` is `cargo build --locked --profile fast` and writes `target/fast/charter`. The size-optimized binary is `just build-release` (`target/release/charter`). Either binary is valid for this pass. Record which one you used.

Default listen address for the cases below:

```sh
export BASE=http://127.0.0.1:3000
```

`charter serve` binds `0.0.0.0:3000` unless `CHARTER_HOST` / `CHARTER_PORT` or `--host` / `--port` say otherwise. `charter dev` binds `127.0.0.1:3000`. Prefer `charter dev` for a local pass. Use `charter serve` when the case names production policy, Transport Layer Security (TLS), `/setup`, pool size, or a feature toggle.

Postgres is required. Product commands accept `postgres://` and `postgresql://` only. `charter setup` writes a Compose-matching `DATABASE_URL`. `charter dev` starts Compose Postgres when `DATABASE_URL` is unset. Every other database-backed command errors without `DATABASE_URL`.

### Fixtures

Two registries:

1. [`examples/homes.toml`](../examples/homes.toml). Properties, favorites, and a read-only `users` resource. Roles used by the file include `public`, `user`, and `agent`. Import it with:

   ```sh
   "$CHARTER" import config --path examples/homes.toml --apply
   ```

2. A scratch registry you create in an empty directory, so homes data does not hide a bug. Minimum file that declares every name it references:

   ```toml
   [[resources]]
   name = "posts"
   enabled = true
   fields = [{ field = "title", required = true, sortable = true, searchable = true }]

   [[fields]]
   name = "title"
   type = "string"

   [[permissions]]
   resourceName = "posts"
   role = "user"
   action = "read"
   fields = ["title"]

   [[permissions]]
   resourceName = "posts"
   role = "user"
   action = "create"
   fields = ["title"]
   ```

   Save that as `scratch.toml` and import with `--apply` on a database you can throw away. Extend it when a case needs another field, role, or action. An empty or omitted permission `fields` list grants no fields. It does not mean "all fields".

Relation shapes, when a case needs them, follow [Resources](https://charterapp.dev/docs/resources/):

| `relations.type` | Write value |
| --- | --- |
| `many-to-one` | UUID string |
| `one-to-one` | UUID string, unique |
| `one-to-many` | array of child UUIDs on the parent |
| `many-to-many` | array of UUIDs |

`field` defaults to `id`. `name` is the `?include=` alias. Writes send ids inside `attributes`. A `relationships` object on a write is rejected.

### Auth bootstrap

Three credentials. Use a fresh email per pass (`alice-<uuid>@example.test`). Password in examples is `correct-horse-battery-staple` (12 characters, the default minimum).

Session cookie name: `charter_auth_session_token`. Optional short-lived access-token cookie: `charter_access_token`.

```http
POST /api/auth/sign-up/email
Content-Type: application/json

{"name":"Alice Example","email":"alice@example.test","password":"correct-horse-battery-staple"}
```

Expect `200`, a JSON:API body `{ "data": ... }`, and `Set-Cookie: charter_auth_session_token=...`. Then:

```http
POST /api/auth/api-key
Cookie: charter_auth_session_token=<session>
Content-Type: application/json

{"name":"smoke-test"}
```

Expect `201`. `data.type` is `apiKey`. Plaintext is once, under `meta.key`, and starts with `crt_`.

Sign-in also returns `meta.accessToken` starting with `v4.local.` (PASETO v4.local, Platform-Agnostic Security Tokens). Refresh and exchange do the same.

| Credential | Where to send it |
| --- | --- |
| Session cookie | Browser and cookie-jar clients. Console uses this cookie. |
| `Authorization: Bearer crt_…` | `/v1`, `/api/auth/whoami`, `/api/auth/exchange`, `/v1/mcp` |
| `Authorization: Bearer v4.local.…` | Same API routes as the API key. Short-lived. |

Operator routes (`/registry/*`, `/api/admin/whoami`, `/mcp`, `GET /openapi.json?registry=true`) need `users.admin_since` set. A role string of `admin` is not enough. Create that mark with `charter admin create` or `charter admin grant --email …`, or with the one-shot `/setup` flow. `charter dev` seeds `dev@local.host` and prints a password and an API key.

Data-plane and auth success bodies are JSON:API (`{ "data": ... }`). Errors are `{ "errors": [ { "code": "...", ... } ] }` with `Content-Type: application/vnd.api+json`. Registry request bodies are flat JSON. Registry responses are JSON:API documents, the same family as `/v1`.

### Pass and fail recording

Copy this table into the run notes. One row per case you executed. Leave unrun rows out.

```markdown
| ID | Result | Evidence |
| --- | --- | --- |
| AT-HTTP-HEALTH-001 | pass | GET /healthz 200 |
| AT-HTTP-V1-010 | fail | expected 403, got 200 |
```

`pass` means every **Expected** line held, including the negative sibling when you ran it. `fail` means any expected status, body field, exit code, or side effect did not hold. `blocked` means a precondition you cannot meet (no Pro license, no Google OAuth app). Record the blocker in Evidence.

For a failure, also capture the live QA finding shape:

```markdown
### <short title>
- Severity: bug | security | flaky
- ID: AT-...
- Schema: homes.toml or scratch.toml resource names
- Actors: which role, key, or operator
- Repro: the command or curl
- Expected: from this file
- Actual: status, exit code, truncated body
- Happens on: `$CHARTER --version` and git ref
```

### Core and Pro

Paid features are four switches: console, organizations, invitations, and single sign-on (SSO). A missing or rejected license leaves the process running on the free tier. Paid routes stay unmounted.

| Surface | Core (no valid license) | Pro, feature allowed by the key | Forced off |
| --- | --- | --- | --- |
| `/console` | 404 | HTML console | `--no-console` or `CHARTER_DISABLE_CONSOLE=true` |
| `/api/orgs` | 404 | organization API | `--no-organizations` or `CHARTER_DISABLE_ORGANIZATIONS` (this also forces invitations and org SSO off) |
| Invitations | 404 | create, accept, resend | organizations off, or `--no-invitations` / `CHARTER_DISABLE_INVITATIONS` |
| Org SSO `/api/orgs/sso/*` | 404 | OpenID Connect (OIDC) login | organizations off, or `--no-sso` / `CHARTER_DISABLE_SSO` |

Invitations and SSO also require the license to allow those features. Organizations off wins over an invitations or SSO flag left on.

`charter license set` checks a signature and stores the key. It does not mint one. `charter serve` reads `CHARTER_LICENSE_KEY` when that variable is non-empty, otherwise the file from `charter license set`.

Mark every licensed case below with **License.** Run the Core column and the Pro column when you have a key. Without a key, the Core column is the pass condition and the Pro column is `blocked`.

## Shared setup and fixtures

### AT-SETUP-001 Build the binary you will test

**Preconditions.** Repository checkout. Rust toolchain matches CI (`cargo` on `PATH`).

**Steps.**

```sh
just build
./target/fast/charter --version
```

**Expected.** Exit 0. Version matches `Cargo.toml` (`1.0.0-alpha.5` or whatever the checkout prints). The path exists and is executable.

**Negative.** A missing toolchain fails before any Charter behavior. That is an environment problem, not a product failure.

### AT-SETUP-002 `charter setup` scaffolds a scratch project

**Preconditions.** Empty directory. Docker available if you will start Postgres. No existing `.env` in that directory.

**Steps.**

```sh
mkdir -p /tmp/charter-accept && cd /tmp/charter-accept
"$CHARTER" setup --yes
```

**Expected.** Exit 0. The directory contains `.env` (Compose Postgres `DATABASE_URL`, a signing key, `CHARTER_MCP_ROLE`), `compose.yaml` (Postgres and a Grafana/OpenTelemetry stack), and `.gitignore` that ignores `.env`. Existing files are reported skipped when you re-run without `--force`.

**Negative.** Re-run `setup --yes` in the same directory. Files that already exist stay unchanged. `setup --force` overwrites them. Confirm you are not pointing `--force` at a directory you care about.

### AT-SETUP-003 `charter dev` serves loopback and seeds an operator

**Preconditions.** A project from AT-SETUP-002, or a `DATABASE_URL` you can reset. `APP_ENV` is unset or `development`.

**Steps.**

```sh
"$CHARTER" dev --port 3000
```

**Expected.** Process stays up. Bind is `127.0.0.1:3000` unless you passed `--host`. Startup prints URLs and, on a fresh database, the `dev@local.host` password and API key. `GET $BASE/healthz` returns 200. A second `charter dev` against the same database does not rotate that operator.

**Negative.** `APP_ENV=production charter dev` exits 6 with `error[runtime.production_refused]`. A database that already has operators other than `dev@local.host` also exits 6. `--force` starts anyway. `--force --reseed` also rotates the dev admin password and API key. `charter dev` does not mount `/setup`, even when `CHARTER_SETUP_TOKEN` is set.

### AT-SETUP-004 Import homes and confirm three resources

**Preconditions.** Server or at least a reachable database. Operator available (`charter dev` key or `charter admin`).

**Steps.**

```sh
"$CHARTER" import config --path examples/homes.toml
"$CHARTER" import config --path examples/homes.toml --apply
"$CHARTER" resources ls
```

**Expected.** The first command exits 0 and writes nothing (dry run). The second upserts resources, fields, permissions, and webhooks. `resources ls` lists `users`, `properties`, and `favorites`. `users` is read-only (`readOnly = true` in the file).

**Negative.** `import config --path missing.toml` exits 5 (`config.invalid_file`) or 3 (`file.not_found`). A YAML path is `config.invalid_file`. Rows in the database that the file does not name stay live. Removal requires `--prune`, and `--prune` requires `--apply` and `--yes`.

### AT-SETUP-005 Sign up, mint a key, and call whoami three ways

**Preconditions.** Server up. Email/password signup enabled (the default).

**Steps.** Run the three calls in [Auth bootstrap](#auth-bootstrap). Then:

```sh
curl -sS -D- "$BASE/api/auth/whoami" -H "Authorization: Bearer $CRT"
curl -sS -D- "$BASE/api/auth/whoami" -H "Cookie: charter_auth_session_token=$SESSION"
curl -sS -X POST "$BASE/api/auth/sign-in/email" \
  -H 'Content-Type: application/json' \
  -d '{"email":"alice@example.test","password":"correct-horse-battery-staple"}'
```

**Expected.** Whoami with the `crt_` key returns 200 and the user, with no session cookie required. Whoami with the cookie returns 200. Sign-in returns 200, `meta.accessToken` starting with `v4.local.`, and may set `charter_access_token`.

**Negative.** Whoami with no cookie and no Bearer returns 401. Whoami with the same `crt_` key after `DELETE /api/auth/api-key/{id}` returns 401.

### AT-SETUP-006 Operator mark is `admin_since`, not the role name

**Preconditions.** A normal user from AT-SETUP-005. You can run the CLI against the same database.

**Steps.**

```sh
"$CHARTER" users update alice@example.test --role admin
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/registry/resources" \
  -H "Authorization: Bearer $CRT"
"$CHARTER" admin grant --email alice@example.test
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/registry/resources" \
  -H "Authorization: Bearer $CRT"
```

**Expected.** After the role change alone, `GET /registry/resources` is 401. After `admin grant`, the same key returns 200. `charter admin ls` shows the email and a grant time. Grant is idempotent: a second grant keeps the original time.

**Negative.** `charter admin revoke --email alice@example.test` returns the next registry call to 401. Revoke does not ban the user. Data-plane calls with the same key still succeed when Role-Based Access Control (RBAC) allows them.

## Environment and configuration

Canonical list: [env-vars.md](env-vars.md) and `.env.example`. License variables in this section are read by the binary or the license signer and are absent from `docs/env-vars.md`. Record that gap if a customer-facing setting is missing from the env doc.

Load order, highest first: command-line flag, real environment, env file, built-in default. The file is the first of `--env-file`, `CHARTER_ENV_FILE`, `./.env` that is selected. A variable already exported wins over the same key in the file. `KEY=` leaves the variable unset. A line without `=` is `config.env_file_malformed` (`path:line`). An explicit `--env-file` that cannot be read is `config.env_file_unreadable` (exit 5). A missing `./.env` is not an error.

Flag-backed booleans accept `1`/`true`/`on`/`yes` and `0`/`false`/`off`/`no` (any case, trimmed). Anything else is a usage error, exit 2, under `charter serve` or `mcp`. Literal booleans in the auth section accept only the exact string named in the case.

### AT-ENV-001 `--env-file` beats `CHARTER_ENV_FILE` and `./.env`

**Preconditions.** Three files with different `CHARTER_PORT` values.

**Steps.**

```sh
printf 'CHARTER_PORT=3001\n' > /tmp/a.env
printf 'CHARTER_PORT=3002\n' > /tmp/b.env
CHARTER_ENV_FILE=/tmp/b.env "$CHARTER" --env-file /tmp/a.env serve --help
```

**Expected.** The process loads `/tmp/a.env`. Help itself does not bind, so confirm with a command that reports the effective port (start `serve` and read the listen line, or `GET` the bound port). The flag path wins over `CHARTER_ENV_FILE`.

**Negative.** `charter --env-file /tmp/does-not-exist health` exits 5, `config.env_file_unreadable`. `CHARTER_ENV_FILE` set inside an env file does nothing, because the path is chosen before the file is parsed.

### AT-ENV-002 Malformed env file

**Preconditions.** A file whose second line is `NOT_A_PAIR`.

**Steps.**

```sh
printf 'CHARTER_PORT=3000\nNOT_A_PAIR\n' > /tmp/bad.env
"$CHARTER" --env-file /tmp/bad.env health
```

**Expected.** Exit 5, `config.env_file_malformed`, detail includes `/tmp/bad.env:2`. Same rule for an implicit `./.env`.

**Negative.** Blank lines and `#` comments are skipped. `export KEY=VALUE` is accepted. Quoted values are unquoted.

### AT-ENV-003 `DATABASE_URL` is required except for `charter dev`

**Preconditions.** Postgres may be down. Variable unset in the environment and in the env file.

**Steps.**

```sh
env -u DATABASE_URL "$CHARTER" health
env -u DATABASE_URL "$CHARTER" migrate
env -u DATABASE_URL "$CHARTER" serve
```

**Expected.** Each exits 5, `config.missing_env`. The message names `DATABASE_URL`. There is no `--database-url` flag.

**Negative.** `env -u DATABASE_URL "$CHARTER" dev` derives a Compose URL from `CHARTER_API_NAME` (or the project slug) and runs `docker compose up -d postgres` when needed. `sqlite:` URLs are not a supported product path. Do not file a SQLite case unless `kernel::db::connect` grows that scheme again.

### AT-ENV-004 `DATABASE_URL` with a bad host

**Preconditions.** None.

**Steps.**

```sh
DATABASE_URL='postgres://user:secret@127.0.0.1:1/charter' "$CHARTER" health --connect
```

**Expected.** Exit 1, `db.connect_failed`. The summary names the server and does not print `secret`. `charter health` (no `--connect`) exits 0 and prints the database target without opening a socket.

**Negative.** A non-Postgres scheme is a connect or config failure, not a silent SQLite fallback.

### AT-ENV-005 `DATABASE_MAX_CONNECTIONS`

**Preconditions.** Valid `DATABASE_URL`. `charter serve` only. Default is 10.

**Steps.**

```sh
DATABASE_MAX_CONNECTIONS=4 "$CHARTER" serve
DATABASE_MAX_CONNECTIONS=nope "$CHARTER" serve
```

**Expected.** `4` starts. `nope` exits 5, `config.invalid_env`, and names the variable and the value. The flag does not exist. Other subcommands ignore this variable.

**Negative.** Empty `DATABASE_MAX_CONNECTIONS=` is unset and falls through to 10.

### AT-ENV-006 `CHARTER_STATEMENT_TIMEOUT_MS`

**Preconditions.** Valid database. `charter serve` only. Unset means no statement timeout.

**Steps.** Start serve with `CHARTER_STATEMENT_TIMEOUT_MS=50`. Run a query you expect to be fast (`GET /healthz`, `GET /readyz`). Then set the variable to `slow`.

**Expected.** A numeric value is accepted and applied as Postgres `statement_timeout` on pooled connections. A non-number exits 5, `config.invalid_env`.

**Negative.** Unset does not install a timeout. Do not assert a specific cancelled-query error unless you issue a statement you know exceeds 50 ms.

### AT-ENV-007 `CHARTER_HOST` and `CHARTER_PORT`

**Preconditions.** Port 3010 is free.

**Steps.**

```sh
"$CHARTER" serve --host 127.0.0.1 --port 3010
CHARTER_HOST=127.0.0.1 CHARTER_PORT=3010 "$CHARTER" serve
"$CHARTER" dev --port 3010
```

**Expected.** The flag wins when both flag and variable are set. `serve` default host is `0.0.0.0`, port `3000`. `dev` default host is `127.0.0.1`. `GET http://127.0.0.1:3010/healthz` returns 200.

**Negative.** `CHARTER_PORT=nope` is a usage error, exit 2, because the port is a flag-backed number. `dev --host 0.0.0.0` without `COOKIE_SIGNING_KEY` refuses to start (`config.invalid_env`).

### AT-ENV-008 `CHARTER_HTTP_WORKERS`

**Preconditions.** `charter serve` only.

**Steps.**

```sh
CHARTER_HTTP_WORKERS=2 "$CHARTER" serve
CHARTER_HTTP_WORKERS=many "$CHARTER" serve
```

**Expected.** `2` starts. Unset uses the available core count. `many` exits 5, `config.invalid_env`.

**Negative.** `charter dev` does not take this variable as a worker-count override. Use `serve` when you need to size threads.

### AT-ENV-009 `CHARTER_API_NAME`

**Preconditions.** Docs enabled.

**Steps.** Set `CHARTER_API_NAME="Acme API"`, start the server, `GET /docs`.

**Expected.** The docs header shows `Acme API`. Unset or empty becomes the MCP registration slug `charter` (`charter mcp --help`, `charter setup`). Default display name is `Charter API`.

**Negative.** The name is not validated as a URL. A slash-heavy name still starts the server. Record the slug `setup` actually prints.

### AT-ENV-010 `CHARTER_BASE_URL`

**Preconditions.** Server up. Default is `http://localhost:3000`.

**Steps.** Set `CHARTER_BASE_URL=https://api.example.test`. Start serve. Inspect OAuth `redirect_uri` if a provider is configured, and the Resource MCP host check (AT-MCP-API-008).

**Expected.** The value is the public base URL. It is a trusted origin without being listed in `CHARTER_TRUSTED_ORIGINS`. Charter does not validate it as a URL. It is not the download origin (`CHARTER_DOWNLOADS_URL`).

**Negative.** A wrong host here makes Resource MCP HTTP return 403 for the real `Host` header. Fix the variable. Do not disable the host check.

### AT-ENV-011 `CHARTER_SETUP_TOKEN`

**Preconditions.** Fresh database with no operator. Token from `openssl rand -base64 32` (at least 32 characters). `charter serve`, not `dev`.

**Steps.** Start `serve` with the token set. `GET` and `POST /setup` with the shared secret. Submit the first operator.

**Expected.** `/setup` is mounted. A successful submit creates the operator, shows an API key once, and that same secret never works again.

**Negative.** Unset or empty: `/setup` is not served (404). A shorter token refuses to start. `charter dev` ignores the variable. There is no flag, so the secret stays off argv.

### AT-ENV-012 TLS certificate and key are a pair

**Preconditions.** A certificate and key you control. `charter serve` only. `charter dev` has no TLS flags and stays plaintext.

**Steps.**

```sh
"$CHARTER" serve --tls-cert "$CERT" --tls-key "$KEY" --health-addr 127.0.0.1:3001
"$CHARTER" serve --tls-cert "$CERT"
```

**Expected.** With cert, key, and `--health-addr`, the API port speaks HTTPS only. `GET http://127.0.0.1:3001/healthz` returns 200 and that listener serves no other route. A value containing `-----BEGIN` is PEM. Anything else is a filesystem path. The two-character sequence `\n` counts as a newline.

**Negative.** Cert without key, key without cert, missing `--health-addr`, or a health address equal to the API bind is exit 5, `config.invalid_tls`. The message names the flag.

### AT-ENV-013 `CHARTER_TLS_CLIENT_CA`

**Preconditions.** AT-ENV-012 passing, plus a client CA.

**Steps.** Start serve with `--tls-client-ca`. Call HTTPS with a client cert chaining to that CA, and again without a client cert.

**Expected.** Omit the CA for HTTPS without client auth. With the CA set, handshakes that do not present a certificate chaining to it are rejected. Probes that cannot present a client certificate use the plaintext `/healthz` listener.

**Negative.** An unparseable CA is `config.invalid_tls`.

### AT-ENV-014 `CHARTER_HEALTH_ADDR`

**Preconditions.** TLS cert and key set.

**Steps.** Set `CHARTER_HEALTH_ADDR=127.0.0.1:3001` and confirm `GET /healthz` on that address. Request `GET /readyz` on the same address.

**Expected.** Required when TLS is on. No default. Must differ from `CHARTER_HOST`:`CHARTER_PORT`. Only `GET /healthz` is served there.

**Negative.** Health address equal to the API bind fails startup (`config.invalid_tls`).

### AT-ENV-015 Feature toggles unmount routes

**Preconditions.** Server restarted after each change. Truthy values: `1`, `true`, `on`, `yes`.

**Steps.** For each row, set the variable (or pass the flag) and request the path.

| ID | Variable | Flag | Unmounted |
| --- | --- | --- | --- |
| AT-ENV-015a | `CHARTER_DISABLE_DOCS` | `--no-docs` | `/docs` and `/docs/assets/*` |
| AT-ENV-015b | `CHARTER_DISABLE_OPENAPI` | `--no-openapi` | `/openapi.json`, `/openapi.yaml`, `/.well-known/api-catalog` |
| AT-ENV-015c | `CHARTER_DISABLE_LLMS` | `--no-llms` | `/llms.txt`, `/llms-full.txt` |
| AT-ENV-015d | `CHARTER_DISABLE_REGISTRY` | `--no-registry` | `/registry/*` |
| AT-ENV-015e | `CHARTER_DISABLE_MCP_SERVER` | `--no-mcp` | `/mcp` and `/v1/mcp` |
| AT-ENV-015f | `CHARTER_DISABLE_SCHEMA_INIT` | `--no-schema-init` | startup `CREATE TABLE IF NOT EXISTS` on `serve` and `mcp` |
| AT-ENV-015g | `CHARTER_DISABLE_WORKER` | `--no-worker` | in-process worker inside `serve` |

**Expected.** Each truthy value returns 404 for the unmounted HTTP paths. `/healthz` still returns 200. The command-line flag wins over the variable. `charter dev` has no `--no-*` surface flags. It still honors the variable when the server crate reads it.

**Negative.** `CHARTER_DISABLE_DOCS=flase` is exit 2 under `serve` (not a silent false). `0`/`false`/`off`/`no`/empty leave the surface mounted. Licensed toggles are AT-ENV-016.

### AT-ENV-016 Licensed feature toggles

**License.** Pro key that allows the feature, and a Core run with no key.

**Preconditions.** See the [Core and Pro](#core-and-pro) matrix.

**Steps.** With a valid key, set each variable and request the path. Repeat with the key unset.

| Variable | Flag | Effect |
| --- | --- | --- |
| `CHARTER_DISABLE_CONSOLE` | `--no-console` | `/console` unmounted |
| `CHARTER_DISABLE_ORGANIZATIONS` | `--no-organizations` | `/api/orgs` unmounted, and invitations and org SSO forced off |
| `CHARTER_DISABLE_INVITATIONS` | `--no-invitations` | invitation create/accept/resend unmounted |
| `CHARTER_DISABLE_SSO` | `--no-sso` | org OIDC settings and `/api/orgs/sso/*` unmounted |

**Expected.** Pro plus toggle off: 404 on that surface, other paid surfaces still mounted when their own toggle is off and the license allows them. Core: 404 even when every `CHARTER_DISABLE_*` value is false.

**Negative.** Organizations disabled forces invitations and SSO off even if their disable flags are false.

### AT-ENV-017 `APP_ENV`

**Preconditions.** Values compared trimmed, any case.

**Steps.**

```sh
APP_ENV=production "$CHARTER" dev
APP_ENV=prod "$CHARTER" dev
APP_ENV=development "$CHARTER" dev
APP_ENV=weird "$CHARTER" serve --host 127.0.0.1
```

**Expected.** `production` and `prod` make `charter dev` exit 6 (`runtime.production_refused`) and make `COOKIE_SIGNING_KEY` mandatory. `development`, `dev`, `local`, `test`, `testing`, and `ci` are non-production. Anything else counts as unspecified, which is also non-production for the dev refusal.

**Negative.** Unspecified on a public bind still needs a signing key. See AT-X-001.

### AT-ENV-018 `COOKIE_SIGNING_KEY`

**Preconditions.** Key is at least 64 bytes. `openssl rand -base64 64`.

**Steps.**

```sh
APP_ENV=production "$CHARTER" serve
APP_ENV=production COOKIE_SIGNING_KEY=short "$CHARTER" serve
COOKIE_SIGNING_KEY="$(openssl rand -base64 64)" "$CHARTER" serve --host 0.0.0.0
```

**Expected.** Production without a key refuses to start. A short key fails `AppState` construction anywhere, so the server does not start. On loopback with `APP_ENV` not production, an unset key uses the built-in dev key and the server starts. Cookies are `Secure` when the bind is not loopback or `APP_ENV` is production.

**Negative.** `charter dev --host 0.0.0.0` without this key exits with `config.invalid_env`. The dev key is published in source. Do not use it on a public bind.

### AT-ENV-019 `SESSION_TTL_SECONDS` and `ACCESS_TOKEN_TTL_SECONDS`

**Preconditions.** Defaults: session 604800 (7 days), access token 900 (15 minutes).

**Steps.** Sign in with `ACCESS_TOKEN_TTL_SECONDS=60`. Read `Max-Age` on `charter_access_token` if the cookie is set. Repeat with `ACCESS_TOKEN_TTL_SECONDS=nope`.

**Expected.** A whole number of seconds is honored. A value that does not parse falls back to the default with no error (duration parser, not `config.invalid_env`).

**Negative.** Do not treat a typo as a startup failure for these two. Confirm the fallback by checking the cookie lifetime against the default 900 seconds.

### AT-ENV-020 `TOKEN_SIGNING_KEY`

**Preconditions.** 32 raw bytes, or base64 that decodes to exactly 32 bytes (`openssl rand -base64 32`). Default is derived from `COOKIE_SIGNING_KEY`.

**Steps.** Start serve with a valid key, mint an access token, restart with a different key, call `GET /api/auth/whoami` with the old Bearer token.

**Expected.** Valid length starts. The old token is rejected after the key change. Any other length stops the server from starting.

**Negative.** A 16-byte key is a startup failure, not a first-request 500.

### AT-ENV-021 `CHARTER_DEFAULT_ROLE`

**Preconditions.** Default `user`.

**Steps.** Set `CHARTER_DEFAULT_ROLE=member`. Sign up without choosing a role. `charter users view` the new email.

**Expected.** The stored role is `member`.

**Negative.** An unknown role still signs the user up. They then receive 403 on resources that only grant `user`, which is correct RBAC, not a signup bug.

### AT-ENV-022 `CHARTER_TRUSTED_ORIGINS` and `CHARTER_TRUSTED_PROXIES`

**Preconditions.** `CHARTER_TRUSTED_ORIGINS` is extra OAuth callback origins, comma-separated, not validated per entry. `CHARTER_BASE_URL` is already trusted.

**Steps.** Set `CHARTER_TRUSTED_ORIGINS=https://app.example.test`. Set `CHARTER_TRUSTED_PROXIES=10.0.0.1,not-an-ip`. Sign in repeatedly from a client whose peer is `10.0.0.1` and send `X-Forwarded-For`.

**Expected.** The extra origin is accepted as an OAuth `callbackURL`. Charter logs a warning and drops `not-an-ip`, leaving `10.0.0.1` in force. Only listed peer IPs may supply `X-Forwarded-For` or `X-Real-Ip` for rate limiting.

**Negative.** An untrusted `Origin` is not reflected by CORS. See AT-X-004. A client that is not a trusted proxy does not get to pick its rate-limit bucket via `X-Forwarded-For`.

### AT-ENV-023 `ENABLE_EMAIL_PASSWORD_LOGIN`

**Preconditions.** Literal boolean. Only the exact string `false` disables the routes. Default treats the routes as on.

**Steps.**

```sh
ENABLE_EMAIL_PASSWORD_LOGIN=false "$CHARTER" serve
```

Then `POST /api/auth/sign-up/email` and `POST /api/auth/sign-in/email`.

**Expected.** Both routes are disabled. `ENABLE_EMAIL_PASSWORD_LOGIN=False` or `0` does not disable them (unrecognized values fall back to the default).

**Negative.** Disabling login does not unmount `/v1` or API-key whoami for an existing session.

### AT-ENV-024 `ENABLE_PASSWORD_SIGNUP`

**Preconditions.** Only the exact string `false` disables signup. Default on.

**Steps.** Set `ENABLE_PASSWORD_SIGNUP=false`. `POST /api/auth/sign-up/email` and `POST /api/auth/sign-in/email` for an existing user.

**Expected.** Signup is rejected. Sign-in for an existing password user still works (invite-only).

**Negative.** `ENABLE_PASSWORD_SIGNUP=0` leaves signup on.

### AT-ENV-025 `REQUIRE_EMAIL_VERIFICATION`

**Preconditions.** Only the exact string `true` enables the check. Default off.

**Steps.** Set `REQUIRE_EMAIL_VERIFICATION=true`. Sign up, then `POST /api/auth/sign-in/email` before any verification.

**Expected.** Sign-in rejects the unverified account. With the variable unset, the same sign-in returns 200.

**Negative.** `REQUIRE_EMAIL_VERIFICATION=1` does not enable the check.

### AT-ENV-026 Password policy variables

**Preconditions.** Defaults: `PASSWORD_MIN_LENGTH=12`. The four `PASSWORD_REQUIRE_*` flags default off and enable only on the exact string `true`. Length is Unicode scalar values, not bytes.

**Steps.** Set `PASSWORD_MIN_LENGTH=16` and `PASSWORD_REQUIRE_NUMBER=true`. Sign up with `correct-horse-battery-staple` and with a 16-character password that has a digit.

**Expected.** The short password and the password without a digit fail validation. The error names the rule (`min_length`, `password_uppercase`, `password_lowercase`, `password_number`, `password_special`). It is a validation error, not `config.invalid_env`. `PASSWORD_REQUIRE_SPECIAL` means a character that is not a letter, digit, or whitespace.

**Negative.** `PASSWORD_MIN_LENGTH=lots` falls back to 12 with no startup error. `PASSWORD_REQUIRE_NUMBER=1` leaves the rule off.

### AT-ENV-027 Google and GitHub OAuth

**Preconditions.** A provider turns on only when both client id and client secret are set. Scopes are fixed.

**Steps.** Set `AUTH_GOOGLE_CLIENT_ID` only. `GET /api/auth/oauth/google/authorize`. Then set both id and secret (and the three URL overrides if you are using a mock).

| Variable | Default |
| --- | --- |
| `AUTH_GOOGLE_CLIENT_ID`, `AUTH_GOOGLE_CLIENT_SECRET` | unset, provider off |
| `AUTH_GITHUB_CLIENT_ID`, `AUTH_GITHUB_CLIENT_SECRET` | unset, provider off |
| `AUTH_{GOOGLE,GITHUB}_AUTH_URL` | provider's published URL |
| `AUTH_{GOOGLE,GITHUB}_TOKEN_URL` | provider's published URL |
| `AUTH_{GOOGLE,GITHUB}_USERINFO_URL` | provider's published URL |

**Expected.** One half missing leaves the provider off with no warning. Both halves set: `GET /api/auth/oauth/google/authorize` returns 302 and sets an encrypted state cookie. URL overrides exist for a staging identity provider or a mock. Happy-path callback cases are AT-HTTP-AUTH-014.

**Negative.** `GET /api/auth/oauth/google/callback` with a state minted for GitHub is rejected (cookbook `callback_state_minted_for_other_provider_rejected`).

### AT-ENV-028 Mail variables

**Preconditions.** Default `MAIL_MAILER=log` (writes to tracing). Invitations need mail.

| Variable | Default | Rule |
| --- | --- | --- |
| `MAIL_MAILER` | `log` | `smtp` or `log` |
| `MAIL_FROM_ADDRESS` | unset | required when mailer is `smtp` |
| `MAIL_FROM_NAME` | `Charter` | used when an address is set |
| `MAIL_URL` | unset | `smtp://` or `smtps://` wins over the discrete host variables |
| `MAIL_HOST` | `127.0.0.1` | used when `MAIL_URL` is unset |
| `MAIL_PORT` | `587` | |
| `MAIL_USERNAME`, `MAIL_PASSWORD` | unset | |
| `MAIL_SCHEME` | `auto` | `smtp`, `smtps`, or `auto` (`smtps` when the port is 465) |
| `MAIL_EHLO_DOMAIN` | host of `CHARTER_BASE_URL` | SMTP EHLO / HELO |

**Steps.** Leave the mailer at `log` and send an invitation in a non-production Pro stack. Then set `APP_ENV=production` with invitations enabled and `MAIL_MAILER` left at `log`.

**Expected.** `log` delivers by tracing locally. Production Pro with invitations enabled and no SMTP From/host refuses to start. There is no native SES API driver. Point `MAIL_*` at an SES SMTP endpoint if you need SES.

**Negative.** `MAIL_URL` set to a bad scheme should fail mail delivery or startup in the way the process reports. Record the exact error. Do not invent a second driver.

### AT-ENV-029 `CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS`

**Preconditions.** Default false. A webhook URL on `127.0.0.1`.

**Steps.** Create a webhook aimed at `http://127.0.0.1:<port>/hook` with the variable unset. Change a record. Then set the variable to `true` and repeat against a target you control.

**Expected.** Unset, delivery does not reach loopback, private, or link-local addresses (request-forgery guard). `true` allows those targets.

**Negative.** Leave this off on any server that is not deliberately calling an internal mock.

### AT-ENV-030 Worker sizing

**Preconditions.** Queues a first-party job uses: `default`, `imports`, `webhooks`, `mail`. Embedded worker default concurrency is 4. `charter work` visibility timeout default is 300 seconds.

**Steps.**

```sh
"$CHARTER" serve --no-worker
"$CHARTER" work --queue webhooks --concurrency 2 --visibility-timeout 900
CHARTER_WORK_QUEUES=imports,webhooks "$CHARTER" work
```

**Expected.** `--no-worker` serves HTTP and does not drain jobs. `charter work` applies migrations, then drains the named queues. The flag wins over `CHARTER_WORKER_CONCURRENCY`, `CHARTER_WORK_QUEUES`, `CHARTER_WORK_CONCURRENCY`, and `CHARTER_WORK_VISIBILITY_TIMEOUT`. Comma-separated queues because a variable cannot repeat `--queue`.

**Negative.** A non-numeric concurrency is exit 2. A visibility timeout shorter than a job's runtime can double-run that job. Pick a timeout longer than the slowest job you expect.

### AT-ENV-031 `CHARTER_MCP_ROLE`

**Preconditions.** Admin MCP (`charter mcp` or `POST /mcp`). No default. Blank counts as unset.

**Steps.** Call `list_records` with the variable unset, then with `CHARTER_MCP_ROLE=user` after importing scratch permissions for `user`.

**Expected.** Unset, `get_record` and `list_records` refuse. With the role set, those tools return only fields that role's `read` permission grants. Resource MCP (`charter mcp api`, `/v1/mcp`) ignores this variable.

**Negative.** A permission filter that uses `claim:` matches nothing on Admin MCP, because there is no per-request user. The list is empty or the record is not found. It is not a leak of every row.

### AT-ENV-032 `CHARTER_API_KEY` and `CHARTER_MCP_STRICT`

**Preconditions.** `CHARTER_API_KEY` is the Resource MCP stdio credential (`crt_…` or an access token). Prefer the environment over `--api-key`.

**Steps.**

```sh
CHARTER_API_KEY="$CRT" "$CHARTER" mcp api
CHARTER_MCP_STRICT=true "$CHARTER" mcp
```

**Expected.** `mcp api` authenticates as that principal. `--api-key` overrides or supplies the same secret for a one-off. `CHARTER_MCP_STRICT=true` narrows the protocol to `2026-07-28` and rejects an older client handshake (cookbook `strict_mode_rejects_a_legacy_client`). Default strict is false. The boolean uses the same truthy parser as the disable flags.

**Negative.** `mcp api` with neither env nor `--api-key` exits before it serves tools. A strict server rejects a legacy initialize. Record the JSON-RPC error.

### AT-ENV-033 OpenTelemetry and logs

**Preconditions.** `OTEL_EXPORTER_OTLP_ENDPOINT` unset by default. `RUST_LOG` default `info`. `CHARTER_OTEL_CAPTURE_SQL` default false.

**Steps.** Start serve with no OTLP endpoint and request `/healthz`. Then set `OTEL_EXPORTER_OTLP_ENDPOINT` to a collector you control, and `CHARTER_OTEL_CAPTURE_SQL=true`.

**Expected.** Unset endpoint: telemetry is a no-op and logs go to stderr. A broken exporter warns and falls back. It does not fail startup. `RUST_LOG=info,charter_server=debug` overrides the level `-v` would pick. An unparseable `RUST_LOG` is discarded. SQL text is absent from spans until `CHARTER_OTEL_CAPTURE_SQL=true`.

SDK variables still apply because Charter does not set them: `OTEL_EXPORTER_OTLP_TIMEOUT`, `_COMPRESSION`, `_HEADERS`, `_PROTOCOL`, and the per-signal `_TRACES_`, `_METRICS_`, and `_LOGS_` forms. `OTEL_RESOURCE_ATTRIBUTES` is read, then Charter sets `service.name` and `service.version`, and those win. `OTEL_SERVICE_NAME` has no effect.

**Negative.** Do not expect `OTEL_SERVICE_NAME=custom` to change the exported service name.

### AT-ENV-034 CLI path variables

| Variable | Flag | Default | Case |
| --- | --- | --- | --- |
| `CHARTER_VERBOSE` | `-v` | `0` | AT-CLI-GLOBAL-002 |
| `CHARTER_CONFIG_PATH` | `--path` on `import config`, `--config` on `dev` | `charter.toml` | flag, then variable, then default |
| `CHARTER_EXPORT_PATH` | `--path` on `export` | `charter.toml` | an existing file is still refused |
| `CHARTER_NO_WATCH` | `--no-watch` on `dev` | false | truthy parser matches `CHARTER_DISABLE_WORKER` |
| `CHARTER_DOWNLOADS_URL` | none | `https://downloads.charterapp.dev` | AT-CLI-UPGRADE-001 |

**Steps.** `CHARTER_CONFIG_PATH=scratch.toml "$CHARTER" import config` (no `--path`). `CHARTER_EXPORT_PATH=/tmp/out.toml "$CHARTER" export` twice.

**Expected.** The variable selects the file when the flag is absent. The second export exits 4, `file.exists`.

**Negative.** `CHARTER_DOWNLOADS_URL=http://example.com` is rejected. `http` is accepted only for localhost and loopback. This variable is not `CHARTER_BASE_URL`.

### AT-ENV-035 `CHARTER_LICENSE_KEY`

**License.** Any string. This variable is not listed in `docs/env-vars.md`.

**Preconditions.** No token on the command line.

**Steps.**

```sh
"$CHARTER" license set
CHARTER_LICENSE_KEY='not-a-token' "$CHARTER" license set
```

**Expected.** With the variable unset, exit 5, `config.missing_env`, and the next step says to paste a key or set `CHARTER_LICENSE_KEY`. A non-empty value is the token `license set` checks. `charter serve` uses a non-empty `CHARTER_LICENSE_KEY` in preference to the stored file. Empty is ignored and the file is read instead.

**Negative.** A bad token exits with `config.invalid_file` and does not replace a previously stored good key. Serve with a bad key logs that paid features stay off and keeps running.

### AT-ENV-036 `CHARTER_LICENSE_PATH` and `CHARTER_LICENSE_TRUSTED_KEYS`

**Preconditions.** Default path is `$XDG_CONFIG_HOME/charter/license`, or `$HOME/.config/charter/license` when `XDG_CONFIG_HOME` is unset. `CHARTER_LICENSE_PATH` replaces that path when set (it is the file path, not a directory).

**Steps.** `charter license set` with a valid token and `CHARTER_LICENSE_PATH=/tmp/charter-license`. Confirm the file contents are the token. Then set `CHARTER_LICENSE_TRUSTED_KEYS` to a string that is not `kid:base64` pairs.

**Expected.** The key is written only after signature verification. A bad `CHARTER_LICENSE_TRUSTED_KEYS` value exits 5, `config.invalid_env`. The next step says to use comma-separated `kid:base64` pairs. Embedded public keys still verify tokens signed by the shipped key when the variable is unset.

**Negative.** `CHARTER_LICENSE_SIGNING_KEY` is the signer secret (base64 of 64 bytes) for `crates/license_signer` and the license server. `charter serve` does not use it to turn features on. Do not put the signing secret on the API host as a substitute for `CHARTER_LICENSE_KEY`.

### AT-ENV-037 `CHARTER_LICENSE_URL` and `CHARTER_LICENSE_API_KEY`

**Preconditions.** A stored license from AT-ENV-035. These variables are not in `docs/env-vars.md`.

**Steps.**

```sh
"$CHARTER" license refresh
CHARTER_LICENSE_URL=https://license.example "$CHARTER" license refresh
```

**Expected.** Without `CHARTER_LICENSE_URL`, exit 5, `config.missing_env`. With the URL set, refresh `GET`s `{url}/v1/licenses?license_id__eq={id}&_limit=1`. When `CHARTER_LICENSE_API_KEY` is set, the request sends `Authorization: Bearer <key>`. A network failure or a non-success status leaves the stored key in place (`kept the stored license`). A `404` from the license server can clear it (`removed the stored license; paid features stay off`). A newer token in the JSON:API `data[0].attributes.token` replaces the file.

**Negative.** Signer-only variables `CHARTER_LICENSE_API_URL` and `CHARTER_LICENSE_SIGNING_KID` belong to the signer binary, not to `charter serve`. Skip them on an API-only pass.

### AT-ENV-038 Names that look like Charter settings and are not

**Preconditions.** None.

**Steps.** Export `POSTGRES_USER`, `CHARTER_IMAGE`, `OTEL_SERVICE_NAME`, and `BETTER_AUTH_URL`. Restart serve.

**Expected.** `POSTGRES_*` is consumed by the `postgres` image in `compose.yaml`, not by the binary. `CHARTER_IMAGE` is a `just` variable. `GF_PATHS_DATA` is Grafana. `OTEL_SERVICE_NAME` does not rename the service. `BETTER_AUTH_URL` is no longer read. Use `CHARTER_BASE_URL`.

**Negative.** Setting `POSTGRES_PASSWORD` without changing `DATABASE_URL` does not retarget Charter.

## CLI

Global flags on every subcommand: `-v` / `--verbose` (repeatable count, or `CHARTER_VERBOSE` as an absolute level 0–255), `--json`, `--env-file`. `--json` on a failure prints one JSON object to stderr and leaves stdout empty. Exit codes: 0 success, 1 generic, 2 usage, 3 not found, 4 conflict, 5 config, 6 refused, 7 cancelled. Codes are listed in [cli-errors.md](cli-errors.md).

Hidden command `dump-cli` prints the clap tree (`--format json`, `-o PATH`). It is not a product surface. Skip it unless you are diffing help text.

`keys` is not a top-level command. Key helpers live under `admin key`, `service-account key`, and `api-keys`.

Management commands talk to Postgres directly. They need `DATABASE_URL` and do not send your operator cookie.

### AT-CLI-GLOBAL-001 `--json` shape

**Preconditions.** Database up. At least one resource.

**Steps.**

```sh
"$CHARTER" resources ls --json > /tmp/resources.json
"$CHARTER" resources view does-not-exist --json > /tmp/empty.json
echo "stdout bytes: $(wc -c < /tmp/empty.json)"
```

**Expected.** Success writes a JSON document to stdout. Failure writes nothing to stdout, exits 3, and prints `{"error":{"code":"lookup.not_found",...}}` on stderr. `fields` and `next_steps` are present as arrays.

**Negative.** `--json-lines` and `--format=json` do not enable JSON errors. `--json` after `--` is a value, not the flag.

### AT-CLI-GLOBAL-002 Verbosity

**Preconditions.** None.

**Steps.**

```sh
"$CHARTER" -vv health
CHARTER_VERBOSE=2 "$CHARTER" health
CHARTER_VERBOSE= "$CHARTER" health
```

**Expected.** `-vv` is level 2. `CHARTER_VERBOSE=2` is level 2 even without `-v`. Empty `CHARTER_VERBOSE=` is level 0, not a clap abort. `RUST_LOG`, when set and parseable, overrides the level `-v` computes.

**Negative.** `CHARTER_VERBOSE=nope` is a usage error, exit 2.

### AT-CLI-SETUP-001 `setup` defaults

**Preconditions.** Empty directory. Covered in detail by AT-SETUP-002.

**Steps.** `"$CHARTER" setup --help` and `"$CHARTER" setup my-api --yes` in a temp directory.

**Expected.** Help lists `PATH`, `--yes` / `-y`, and `--force`. `--yes` skips prompts and takes the default API name. The command writes `.env`, `compose.yaml`, and `.gitignore`, and prints MCP client hints for `claude`, `codex`, and `gemini` when those binaries are on `PATH`.

**Negative.** `--json` on a prompt-driven run does not prompt. Pass `--yes` or accept a usage error.

### AT-CLI-DEV-001 `dev` flags

**Preconditions.** AT-SETUP-003.

**Steps.** `"$CHARTER" dev --help`.

**Expected.** Flags: `--host`, `--port` / `-p`, `--force`, `--reseed`, `--config`, `--no-watch`. Defaults: loopback, port 3000, watch `charter.toml` (or `CHARTER_CONFIG_PATH` / `--config`). Saving the watched file applies it. Removing a resource from the file drops that resource's data table. `--no-watch` leaves the file alone.

**Negative.** Production and foreign-admin refusals are exit 6. Public bind without `COOKIE_SIGNING_KEY` is `config.invalid_env`. `--reseed` without a database you can afford to rotate is out of scope for a shared environment.

### AT-CLI-SERVE-001 `serve` starts and lists surfaces

**Preconditions.** `DATABASE_URL` set. Schema can be applied on startup (default).

**Steps.**

```sh
"$CHARTER" serve --host 127.0.0.1 --port 3000
```

**Expected.** Process stays up. `GET /healthz` is 200. With defaults and a license as in the matrix, docs, OpenAPI, llms.txt, registry, MCP, and the worker are on. Startup applies the schema unless `--no-schema-init`.

**Negative.** Missing `DATABASE_URL` is exit 5. TLS failures are AT-ENV-012. `--no-worker` leaves jobs queued until `charter work` runs.

### AT-CLI-SERVE-002 Every `--no-*` flag parses

**Preconditions.** Help text only, then one live flag from AT-ENV-015.

**Steps.** `"$CHARTER" serve --help`.

**Expected.** Help documents `--no-docs`, `--no-openapi`, `--no-llms`, `--no-registry`, `--no-mcp`, `--no-schema-init`, `--no-console`, `--no-organizations`, `--no-invitations`, `--no-sso`, `--no-worker`, `--worker-concurrency`, `--tls-cert`, `--tls-key`, `--tls-client-ca`, `--health-addr`, `--host`, `--port`. Each `--no-*` matches the variable in AT-ENV-015 and AT-ENV-016.

**Negative.** Unknown flag exits 2.

### AT-CLI-HEALTH-001 `health`, `--connect`, `--migrations`

**Preconditions.** Migrated database.

**Steps.**

```sh
"$CHARTER" health
"$CHARTER" health --connect
"$CHARTER" health --migrations
```

**Expected.** No flags: exit 0, prints the database target, opens no socket. `--connect`: exit 0 and `answered` when Postgres accepts a connection within 5 seconds. `--migrations` implies `--connect`. Pending migrations are reported and do not fail the command. A migration that failed partway fails the command (`db.migration_failed`).

**Negative.** `--connect` against a closed port exits 1, `db.connect_failed`. This command is what the container `HEALTHCHECK` runs.

### AT-CLI-MIGRATE-001 Apply and refuse a bare reset

**Preconditions.** `DATABASE_URL` set.

**Steps.**

```sh
"$CHARTER" migrate
"$CHARTER" migrate
"$CHARTER" migrate --reset
```

**Expected.** First migrate exits 0, `Database migrations applied`. Second migrate exits 0 and skips applied migrations. `--reset` without `--yes` exits 6, `args.confirmation_required`, and drops nothing.

**Negative.** `--reset --yes` drops Charter-managed tables and rebuilds the schema. Resource data tables are kept according to the cookbook (`reset_schema_keeps_resource_data_tables`). Do not run `--yes` on a database you need. Missing `DATABASE_URL` exits 5.

### AT-CLI-IMPORT-001 Config dry run, apply, prune

**Preconditions.** `scratch.toml` from the fixtures section. `DATABASE_URL` set.

**Steps.**

```sh
"$CHARTER" import config --path scratch.toml
"$CHARTER" import config --path scratch.toml --apply
"$CHARTER" import config --path scratch.toml --prune
"$CHARTER" import config --path scratch.toml --apply --prune
```

**Expected.** Dry run exits 0, writes nothing, and needs the database to diff. `--apply` upserts resources, fields, permissions, and webhooks and applies the schema if needed. `--prune` without `--apply` is a usage error (the flag requires `--apply`). `--apply --prune` without `--yes` exits 6. `--apply --prune --yes` deletes live rows the file does not name, and deleting a resource drops its data table.

**Negative.** A permission or resource binding that names an undeclared field or resource is `import.undeclared_resource` (exit 1) before or during import. The detail lists each missing name.

### AT-CLI-IMPORT-002 Excel and CSV inference

**Preconditions.** A small `.csv` with a header row, and an `.xlsx` if you have one. No database required for a dry run.

**Steps.**

```sh
"$CHARTER" import csv --path /tmp/notes.csv
"$CHARTER" import csv --path /tmp/notes.csv --resource notes --apply --data
"$CHARTER" import excel --path /tmp/book.xlsx --sheet Sheet1 --apply
```

**Expected.** Dry run prints the inferred resource and fields and writes nothing. CSV columns become string fields. Excel types columns from the values under the header. `--resource` on Excel requires `--sheet`. `--apply` creates the registry rows. `--apply --data` validates, stages, and queues rows. They land when a worker runs. CLI data import does not apply permission checks (there is no user).

**Negative.** Missing sheet is `import.sheet_not_found` and the detail lists sheet names. A header with no letters or digits, or two columns that slugify to the same field, is `import.unusable_column`. More rows than one import accepts is `import.row_limit` (the HTTP cap is 50,000 rows; the CLI uses the same limit). A file that is not the expected format is `import.parse_failed`.

### AT-CLI-EXPORT-001 Export refuses to overwrite

**Preconditions.** Homes or scratch imported.

**Steps.**

```sh
"$CHARTER" export --path /tmp/charter-export.toml
"$CHARTER" export --path /tmp/charter-export.toml
```

**Expected.** First command exits 0 and writes TOML for resources, fields, permissions, and webhooks. Second exits 4, `file.exists`. Default path is `charter.toml` or `CHARTER_EXPORT_PATH`.

**Negative.** Hidden `rel_*` junction tables must not appear as user resources in the export. Re-importing the export must not drop them into the registry as normal resources (QA checklist).

### AT-CLI-RESOURCES-001 List, view, create, enable, disable

**Preconditions.** Database up. A running server if you will check the 60 second cache.

**Steps.**

```sh
"$CHARTER" resources ls
"$CHARTER" resources view posts
"$CHARTER" resources create scratch_notes --description "acceptance" --disabled
"$CHARTER" resources enable scratch_notes
"$CHARTER" resources disable scratch_notes
```

**Expected.** `ls` and `list` both work. `view` and `show` both work. Create builds the data table. Name shape: a lowercase letter or underscore, then lowercase letters, digits, or underscores. Uppercase is refused so `Posts` and `posts` cannot share a table. `--disabled` leaves it unavailable. `--read-only` makes `/v1` writes return 403 even when permissions exist. `--allow-anonymous` allows credential-free reads. Enable and disable on a running server can take up to 60 seconds to show up on `/v1` (resource lookup cache).

**Negative.** `resources create` under `--json` with no name exits 2, `args.missing_required`. A duplicate name is `db.conflict` (exit 4). A name in the reserved `metadata_` prefix is `db.reserved_prefix`.

### AT-CLI-RESOURCES-002 Fields, attach, update-field, detach, delete

**Preconditions.** A field definition from AT-CLI-FIELDS-001. Resource `posts`.

**Steps.**

```sh
"$CHARTER" resources fields posts
"$CHARTER" resources attach posts title --required --sortable --searchable
"$CHARTER" resources update-field posts title --optional
"$CHARTER" resources detach posts title
"$CHARTER" resources detach posts title --yes
"$CHARTER" resources delete scratch_notes
"$CHARTER" resources delete scratch_notes --yes
```

**Expected.** Attach binds an existing field. Flags include `--required`/`--optional`, `--sortable`/`--not-sortable`, `--searchable`/`--not-searchable`, `--unique`/`--not-unique`, `--default-value` (JSON), `--validations` (JSON array), `--generated-from` (JSON object whose `source_field` is already bound). Detach and delete without `--yes` exit 6 and change nothing. With `--yes`, detach drops the binding. Delete drops bindings, permissions, and the data table. Field definitions remain. A later resource that reuses the name starts with an empty table.

**Negative.** `--json` with attach missing `RESOURCE` or `FIELD` exits 2. Detach of an unknown pair is `lookup.not_found` or `registry.not_found` (exit 3).

### AT-CLI-FIELDS-001 Field definition lifecycle

**Preconditions.** Database up.

**Steps.**

```sh
"$CHARTER" fields ls
"$CHARTER" fields create body --type string --display-name Body
"$CHARTER" fields view body
"$CHARTER" fields update body --description "long text"
"$CHARTER" fields delete body
"$CHARTER" fields delete body --yes
```

**Expected.** Create does not bind the field to a resource. Types include `string`, `number`, `boolean`, `datetime`, `timestamp`, `json`, `uuid`, `text`, `enum`, `relation`. `--enum-values` is repeatable or comma-separated. `--relations` is a JSON object. Update cannot rename (`--name` does not exist). Changing `--type` while the field is bound is refused. Delete without `--yes` exits 6. Delete while still bound is `registry.bound` (exit 1) and tells you to detach first. Existing row JSON keeps the key after a definition is deleted.

**Negative.** Names `id`, `created_at`, `updated_at`, `deleted_at`, and `data` are stored but never read back as attributes. Prefer a different name. `--json` without name or type exits 2.

### AT-CLI-ROLES-001 Roles are derived

**Preconditions.** At least one user and one permission.

**Steps.**

```sh
"$CHARTER" roles ls
"$CHARTER" roles view user
"$CHARTER" roles view no-such-role
```

**Expected.** Exit 0 for `ls`. Output names each role seen on users or permission rows, with a user count and `resource · action` grants. There is no `roles create`. Assign roles with `users update --role` and `permissions create`.

**Negative.** Unknown role exits 3, `lookup.not_found`.

### AT-CLI-PERMS-001 Grant, update, revoke

**Preconditions.** Resource `posts`, field `title` attached.

**Steps.**

```sh
"$CHARTER" permissions ls
"$CHARTER" permissions ls posts --role user
"$CHARTER" permissions create posts user read --fields title
"$CHARTER" permissions view posts user read
"$CHARTER" permissions update posts user read --fields title,body
"$CHARTER" permissions delete posts user read
"$CHARTER" permissions delete posts user read --yes
```

**Expected.** `create` and `grant` are the same command. `delete` and `revoke` are the same command. Actions accepted here: `create`, `read`, `update`, `delete`. `--fields` is required under `--json` (omitting it must not mean all fields). `--filters` and `--checks` are JSON arrays. Update cannot change role or action. Delete without `--yes` exits 6. If you delete the last permission, every role gets 403 on that resource until you grant again.

**Negative.** `permissions create posts user import --fields title` is `registry.invalid`. The `import` action is only produced by `charter import config`, not by this command or by `POST /registry/permissions`. An unknown resource exits 3.

### AT-CLI-PERMS-002 Filters and checks round-trip

**Preconditions.** A field `owner_id` on `posts`.

**Steps.**

```sh
"$CHARTER" permissions create posts user read --fields title,owner_id \
  --filters '[{"field":"owner_id","operator":"eq","claim":"id"}]'
"$CHARTER" permissions create posts user create --fields title,owner_id \
  --checks '[{"field":"owner_id","operator":"eq","claim":"id"}]'
"$CHARTER" permissions update posts user read --clear-filters
```

**Expected.** `permissions view` shows the filter and the check. On create and update, an `eq` check with a claim or a literal overwrites the client value. `--clear-filters` and `--clear-checks` remove them. `--filters` conflicts with `--clear-filters`.

**Negative.** A filter on a field the resource does not have matches no rows (see AT-HTTP-V1-ROW-008). It does not 500.

### AT-CLI-USERS-001 User lifecycle

**Preconditions.** Database up.

**Steps.**

```sh
"$CHARTER" users create --email qa-user@example.test --name QA --role user \
  --password 'correct-horse-battery-staple'
"$CHARTER" users ls --limit 10 --offset 0
"$CHARTER" users view qa-user@example.test
"$CHARTER" users update qa-user@example.test --name "QA Two"
"$CHARTER" users disable qa-user@example.test
"$CHARTER" users enable qa-user@example.test
"$CHARTER" users delete qa-user@example.test
```

**Expected.** Create does not grant operator and does not mint a key. `ls` defaults to limit 100, offset 0. View accepts id or email. Update changes name or role. `--clear-role` removes the role and conflicts with `--role`. Disable stops keys and sessions from authenticating. Enable restores them. Delete without `--yes` exits 6. Delete with `--yes` removes the user and cascades keys and sessions.

**Negative.** Duplicate email is `db.conflict` (exit 4). `--json` without `--email` exits 2. Password is never prompted (the prompt would echo it).

### AT-CLI-KEYS-001 API keys for any user

**Preconditions.** User from AT-CLI-USERS-001.

**Steps.**

```sh
"$CHARTER" api-keys create --email qa-user@example.test --label smoke
"$CHARTER" api-keys ls --email qa-user@example.test
"$CHARTER" api-keys revoke --id "$KEY_ID"
"$CHARTER" api-keys revoke --id "$KEY_ID" --yes
```

**Expected.** Create prints the `crt_` plaintext once. `ls` never prints key material. `--expires-at` is RFC 3339. Omit it for no expiry. Revoke without `--yes` exits 6. After revoke, `GET /api/auth/whoami` with that Bearer returns 401.

**Negative.** `ls` without `--email` exits 2. Unknown id exits 3.

### AT-CLI-ADMIN-001 Operators and their keys

**Preconditions.** Database up. Email not already an operator.

**Steps.**

```sh
"$CHARTER" admin create --email ops@example.test --name Ops \
  --password 'correct-horse-battery-staple'
"$CHARTER" admin ls
"$CHARTER" admin grant --email qa-user@example.test
"$CHARTER" admin revoke --email qa-user@example.test
"$CHARTER" admin key create --email ops@example.test --label cli
"$CHARTER" admin key ls --email ops@example.test
"$CHARTER" admin key revoke --id "$KEY_ID" --yes
```

**Expected.** `create` prints an API key once and sets `admin_since`. `grant` and `enable` are aliases. `revoke` and `disable` are aliases. `key create` supports `--expires-at`. `key ls` hides material. `key revoke` requires `--yes`.

**Negative.** `admin create` under `--json` without `--email` or `--name` exits 2. Revoking operator access does not disable data-plane keys.

### AT-CLI-SA-001 Service accounts

**Preconditions.** A role that has the grants you will test, for example `agent` after homes import.

**Steps.**

```sh
"$CHARTER" service-account create --email ci@example.test --name ci --role agent
"$CHARTER" service-account ls
"$CHARTER" service-account key create --email ci@example.test --label ci
"$CHARTER" service-account disable --email ci@example.test
"$CHARTER" service-account enable --email ci@example.test
"$CHARTER" service-account delete --email ci@example.test
"$CHARTER" service-account delete --email ci@example.test --yes
```

**Expected.** The account has no password. The email is only an identifier. The key works on `/v1` as role `agent` until disable or delete. Disable is reversible. Delete without `--yes` exits 6. Delete with `--yes` cascades keys. `key ls` and `key revoke --yes` match the admin key commands.

**Negative.** `--json` missing `--email`, `--name`, or `--role` exits 2. A disabled account's key returns 401 on `/api/auth/whoami`.

### AT-CLI-WEBHOOKS-001 Webhook lifecycle

**Preconditions.** A public URL you control, or `https://example.com/hook` for create-only checks. See AT-WORK-002 before expecting a delivery.

**Steps.**

```sh
"$CHARTER" webhooks ls
"$CHARTER" webhooks create posts-hook --url https://example.com/hook --event-pattern 'posts.*'
"$CHARTER" webhooks view posts-hook
"$CHARTER" webhooks update posts-hook --event-pattern 'posts.created'
"$CHARTER" webhooks disable posts-hook
"$CHARTER" webhooks enable posts-hook
"$CHARTER" webhooks delete posts-hook
"$CHARTER" webhooks delete posts-hook --yes
```

**Expected.** Create defaults to enabled. `--headers` is a JSON object of strings. `--retry` is a JSON object with `maxAttempts`, `backoffMultiplier`, `initialDelayMs`, `maxDelayMs` (snake_case accepted). `--field-ids` lists field names, not UUIDs. `maxAttempts` above 20 is rejected. Disable stops delivery. Delete without `--yes` exits 6.

**Negative.** `--json` missing name, URL, or pattern exits 2. There is no Admin MCP `update_webhook`. Update stays on this command and on `PATCH /registry/webhooks/{id}`.

### AT-CLI-ORG-001 Organization CLI

**License.** Pro with organizations allowed. On Core the HTTP routes are absent. The CLI still talks to the database. Run it only on a database you can reset, and record whether rows are visible to `/api/orgs`.

**Steps.**

```sh
"$CHARTER" org create --name Acme --slug acme
"$CHARTER" org ls --limit 100 --offset 0
"$CHARTER" org view acme
```

**Expected.** Exit 0. JSON with `--json` includes `id`, `name`, and `slug`. `view` and `show` accept id or slug. `ls` and `list` both work.

**Negative.** A duplicate slug is a conflict (exit 4). Missing `--name` exits 2.

### AT-CLI-LICENSE-001 Set and refresh

**License.** A real signed token from the account page. Do not fabricate a `v4.public.` string and expect success.

**Steps.**

```sh
"$CHARTER" license set "$TOKEN"
"$CHARTER" license refresh
```

**Expected.** `set` prints the license id, email, plan, and file path. `refresh` without `CHARTER_LICENSE_URL` exits 5. With the URL set, behavior matches AT-ENV-037. A missing stored key on refresh exits 5, `config.missing_env`, with a step to run `license set`.

**Negative.** `license set` with no argument and no `CHARTER_LICENSE_KEY` exits 5. An invalid token does not overwrite a good file.

### AT-CLI-MCP-001 Admin stdio banner and schema init

**Preconditions.** `DATABASE_URL` set. `CHARTER_MCP_ROLE` set when you will call record tools. A terminal for the banner.

**Steps.** `"$CHARTER" mcp --help` and, with a TTY, `"$CHARTER" mcp`.

**Expected.** Help describes admin tools and `mcp api`. On a TTY, a banner goes to stderr and names the server `charter` (or the slug from `CHARTER_API_NAME`). stdout stays JSON-RPC only once a client connects. The process applies migrations unless `--no-schema-init`, and it runs a job worker beside the session.

**Negative.** Record tools with `CHARTER_MCP_ROLE` unset return a tool error, not an empty unscoped list. HTTP mounting is AT-MCP-ADMIN-001.

### AT-CLI-MCP-002 Resource stdio

**Preconditions.** `CHARTER_API_KEY` or `--api-key`.

**Steps.**

```sh
CHARTER_API_KEY="$CRT" "$CHARTER" mcp api
"$CHARTER" mcp api --api-key "$CRT"
```

**Expected.** Server name is `{slug}-api` (default `charter-api`). Tool list is the five record tools in [MCP Resource](#mcp-resource). `CHARTER_MCP_ROLE` is ignored.

**Negative.** No key: the process exits before serving. The key on argv is visible in `ps`. Prefer the environment.

### AT-CLI-WORK-001 Standalone worker

**Preconditions.** `DATABASE_URL`. A second terminal can run `serve --no-worker`.

**Steps.**

```sh
"$CHARTER" work --help
"$CHARTER" work --queue imports --concurrency 1
```

**Expected.** Help shows `--queue`, `-c` / `--concurrency` (default 4), `--visibility-timeout` (default 300). The process migrates, then claims jobs until interrupted. Two workers on the same queue do not run the same job twice.

**Negative.** Missing `DATABASE_URL` exits 5. An unknown queue name is recorded as "no jobs ever run" if the worker accepts it and never sees work. Compare with the known queues `default`, `imports`, `webhooks`, `mail`.

### AT-CLI-UPGRADE-001 Upgrade origin and Homebrew refusal

**Preconditions.** Do not replace the binary you are testing unless you can reinstall it. Prefer `--help` plus a dry observation.

**Steps.**

```sh
"$CHARTER" upgrade --help
CHARTER_DOWNLOADS_URL=http://127.0.0.1:9 "$CHARTER" upgrade --help
```

**Expected.** Help shows an optional `VERSION` (`1.2.0` or `v1.2.0`). No version reads `{origin}/latest.json` and installs only when that release is newer. An explicit version installs even when it is older. Archives are Linux musl or macOS, `x86_64` or `aarch64`. `SHA256SUMS` is checked before the binary is replaced. `CHARTER_DOWNLOADS_URL` must be an https origin with no path, or http on localhost/loopback.

**Negative.** A Homebrew cask install exits 6, `upgrade.package_manager`, and tells you to run `brew upgrade --cask charter`. The file is not replaced. `--json` on a failure still uses the CLI error object.

### AT-CLI-ERR-001 Stable codes for the common mistakes

**Preconditions.** Database may be down for the connect case.

**Steps.** Run one command per code and record exit status.

| Code | Exit | Trigger |
| --- | --- | --- |
| `args.missing_required` | 2 | `resources create --json` with stdin not a TTY |
| `args.confirmation_required` | 6 | `migrate --reset`, `resources delete`, `fields delete`, `permissions delete`, `resources detach`, `import config --apply --prune` |
| `config.missing_env` | 5 | `health` without `DATABASE_URL` |
| `config.invalid_env` | 5 | `CHARTER_STATEMENT_TIMEOUT_MS=abc serve` |
| `config.env_file_unreadable` | 5 | `--env-file` missing path |
| `config.env_file_malformed` | 5 | AT-ENV-002 |
| `config.invalid_file` | 5 | `import config --path` of broken TOML |
| `config.invalid_tls` | 5 | `--tls-cert` without `--tls-key` |
| `db.connect_failed` | 1 | `health --connect` to a closed port |
| `registry.not_found` | 3 | `resources view` of a missing name |
| `lookup.not_found` | 3 | `users view nobody@example.test` |
| `file.exists` | 4 | second `export` to the same path |
| `prompt.cancelled` | 7 | cancel an interactive `resources create` |
| `runtime.production_refused` | 6 | `APP_ENV=production charter dev` |
| `upgrade.package_manager` | 6 | `upgrade` on a Homebrew binary |

**Expected.** Stderr starts with `error[<code>]:`. `--json` matches the schema in [cli-errors.md](cli-errors.md). Exit matches the table.

**Negative.** A code missing from that doc is a documentation bug. The CLI test asserts every variant has a row.

## HTTP health and bootstrap

Base URL is `$BASE` (`http://127.0.0.1:3000` unless you changed the port).

### AT-HTTP-HEALTH-001 `GET /healthz` and `GET /readyz`

**Preconditions.** Server up. Postgres accepting connections for the ready check.

**Steps.**

```sh
curl -sS -D- "$BASE/healthz"
curl -sS -D- "$BASE/readyz"
```

**Expected.** Both return 200 with no credentials. `/healthz` does not require the database to answer. `/readyz` probes the database. A database that is down fails `/readyz` and still allows `/healthz` to return 200 if the process is up.

**Negative.** With TLS configured, the plaintext `CHARTER_HEALTH_ADDR` serves `GET /healthz` only. `GET /readyz` on that address is not the health listener's job. Call `/readyz` on the API listener.

### AT-HTTP-HEALTH-002 `/setup` one-shot operator

**Preconditions.** `charter serve` (not `dev`). Fresh database with no `admin_since` user. `CHARTER_SETUP_TOKEN` at least 32 characters. See [DigitalOcean](https://charterapp.dev/docs/digitalocean-app-platform/) and [Docker](https://charterapp.dev/docs/docker/) docs for the page flow.

**Steps.**

```sh
curl -sS -D- "$BASE/setup"
curl -sS -D- -X POST "$BASE/setup" \
  -H 'Content-Type: application/x-www-form-urlencoded' \
  --data-urlencode "token=$CHARTER_SETUP_TOKEN" \
  --data-urlencode "name=Ops" \
  --data-urlencode "email=ops@example.test"
```

**Expected.** `GET` returns an HTML form (token, name, email). `POST` with the matching secret creates the first operator and shows an API key once. The operator has no password. Console sign-in will not accept that account. Send the key as `Authorization: Bearer`. A second `POST` with the same secret fails. The secret stays burned even if you change `CHARTER_SETUP_TOKEN` or remove every operator later.

**Negative.** Unset token: `GET /setup` is 404. Wrong token is rejected and throttled (same window as password auth: 5 failures per 15 minutes, per IP and globally). A short token refuses process start (AT-ENV-011). `charter dev` does not mount this route.

## HTTP auth plane

Routes are mounted at `/api/auth`. Handlers: `crates/server/src/handlers/auth/mod.rs`.

| Method | Path |
| --- | --- |
| POST | `/api/auth/sign-up/email` |
| POST | `/api/auth/sign-in/email` |
| POST | `/api/auth/sign-out` |
| GET | `/api/auth/get-session` |
| POST | `/api/auth/change-password` |
| POST, GET | `/api/auth/api-key` |
| DELETE | `/api/auth/api-key/{id}` |
| GET | `/api/auth/whoami` |
| POST | `/api/auth/token` |
| POST | `/api/auth/refresh` |
| POST | `/api/auth/exchange` |
| GET | `/api/auth/oauth/{provider}/authorize` |
| GET | `/api/auth/oauth/{provider}/callback` |

`{provider}` is `google` or `github` when that provider's id and secret are both set.

### AT-HTTP-AUTH-001 Sign up

**Preconditions.** `ENABLE_PASSWORD_SIGNUP` not the exact string `false`. Unique email. Password meets policy.

**Steps.**

```sh
curl -sS -D- -c /tmp/cj -X POST "$BASE/api/auth/sign-up/email" \
  -H 'Content-Type: application/json' \
  -d '{"name":"Alice Example","email":"alice-1@example.test","password":"correct-horse-battery-staple"}'
```

**Expected.** 200. JSON:API body. `Set-Cookie` includes `charter_auth_session_token` (`HttpOnly`. `Secure` when the bind is not loopback or `APP_ENV` is production).

**Negative.** Duplicate email is a conflict or validation error, not a second user. A body missing `email` or a too-short password is 422 with `errors[]`. `ENABLE_PASSWORD_SIGNUP=false` disables this route (AT-ENV-024).

### AT-HTTP-AUTH-002 Sign in and sign out

**Preconditions.** User from AT-HTTP-AUTH-001.

**Steps.**

```sh
curl -sS -D- -c /tmp/cj -X POST "$BASE/api/auth/sign-in/email" \
  -H 'Content-Type: application/json' \
  -d '{"email":"alice-1@example.test","password":"correct-horse-battery-staple"}'
curl -sS -D- -b /tmp/cj -X POST "$BASE/api/auth/sign-out"
curl -sS -D- -X POST "$BASE/api/auth/sign-out"
```

**Expected.** Sign-in is 200, sets the session cookie, and returns `meta.accessToken` starting with `v4.local.`. Optional `rememberMe` is accepted. Sign-out with a cookie clears the session. Sign-out with no session is 200 and changes nothing.

**Negative.** Wrong password and unknown email return the same indistinct error (no user enumeration). Repeated failures are throttled. `ENABLE_EMAIL_PASSWORD_LOGIN=false` disables both email routes.

### AT-HTTP-AUTH-003 Session read

**Preconditions.** Cookie jar from sign-in, and a client with no cookie.

**Steps.**

```sh
curl -sS -b /tmp/cj "$BASE/api/auth/get-session"
curl -sS "$BASE/api/auth/get-session"
```

**Expected.** With the cookie, 200 and a session plus the included user. With no cookie, `{ "data": null }`.

**Negative.** A forged or badly signed cookie is rejected on `GET /api/auth/whoami`, not treated as a valid session.

### AT-HTTP-AUTH-004 API key mint, list, revoke

**Preconditions.** Session cookie. Cookbook `api_key_flow`.

**Steps.**

```sh
curl -sS -D- -b /tmp/cj -X POST "$BASE/api/auth/api-key" \
  -H 'Content-Type: application/json' -d '{"name":"smoke-test"}'
curl -sS -b /tmp/cj "$BASE/api/auth/api-key"
curl -sS -b /tmp/cj -X DELETE "$BASE/api/auth/api-key/$KEY_ID"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/api/auth/whoami" \
  -H "Authorization: Bearer $CRT"
```

**Expected.** Create is 201, `data.type` is `apiKey`, `meta.key` starts with `crt_` and is not returned again on list. List shows the new row. Delete returns `data: null` and `meta.success: true`. Whoami with the revoked key is 401.

**Negative.** Empty or missing `name` is 422. Delete of an unknown id is 404. A user cannot delete another user's key with their own session.

### AT-HTTP-AUTH-005 Whoami by cookie, API key, and access token

**Preconditions.** Session, `crt_` key, and `meta.accessToken` from sign-in.

**Steps.** Call `GET /api/auth/whoami` three times: cookie only, `Authorization: Bearer crt_…` with no cookie, `Authorization: Bearer v4.local.…` with no cookie.

**Expected.** Each returns 200 and the same user.

**Negative.** No credential is 401. A stub Bearer such as `Bearer no` is 401. On a private `/v1` resource, that same bad Bearer must not fall through to anonymous success (AT-HTTP-AUTH-007).

### AT-HTTP-AUTH-006 Change password

**Preconditions.** Signed-in cookie client.

**Steps.**

```sh
curl -sS -D- -b /tmp/cj -X POST "$BASE/api/auth/change-password" \
  -H 'Content-Type: application/json' \
  -d '{"currentPassword":"correct-horse-battery-staple","newPassword":"correct-horse-battery-staples"}'
curl -sS -D- -X POST "$BASE/api/auth/sign-in/email" \
  -H 'Content-Type: application/json' \
  -d '{"email":"alice-1@example.test","password":"correct-horse-battery-staples"}'
```

**Expected.** Change succeeds. Sign-in with the new password is 200. Sign-in with the old password fails the same way a wrong password fails. Policy is checked before authentication, so a too-short `newPassword` can be 422 even when the caller is unauthenticated.

**Negative.** Wrong `currentPassword` does not change the hash. `GET /api/auth/get-session` after a successful change still resolves for that cookie, or the server issues a fresh session. Record which of the two you observed. Do not require both.

### AT-HTTP-AUTH-007 Anonymous versus invalid credentials

**Preconditions.** Two resources. `notices_anon` with `allow_anonymous_access` and a `public` read grant. `secrets_private` with anonymous access off and a `user` read grant. Seed via scratch TOML or `/registry`.

**Steps.**

```sh
curl -sS -D- "$BASE/v1/notices_anon"
curl -sS -D- "$BASE/v1/secrets_private"
curl -sS -D- "$BASE/v1/secrets_private" -H 'Authorization: Bearer not-a-token'
```

**Expected.** Anonymous `GET` of `notices_anon` is 200. Anonymous `GET` of `secrets_private` is 401 or 403. The bad Bearer on `secrets_private` is an error document, not a 200 empty list from the anonymous grant.

**Negative.** An authenticated user whose role string is empty gets 403, not the anonymous grant, on a resource that allows anonymous reads (cookbook `an_authenticated_user_with_no_role_gets_403_not_the_anonymous_grant`).

### AT-HTTP-AUTH-008 Banned user

**Preconditions.** A signed-up user. Ban with `charter users disable` (stops keys and sessions) or set `users.banned` if you are inspecting the database. Cookbook name: `users_banned_is_enforced`.

**Steps.** Sign in as that user. Mint a key, ban, then `GET /api/auth/whoami` with the cookie and with the key.

**Expected.** Sign-in is rejected. Existing cookie and Bearer whoami return 401.

**Negative.** A disabled service account behaves the same on its keys (AT-CLI-SA-001).

### AT-HTTP-AUTH-009 Password token endpoint

**Preconditions.** Existing user. Cookbook `token_exchange`.

**Steps.**

```sh
curl -sS -D- -X POST "$BASE/api/auth/token" \
  -H 'Content-Type: application/json' \
  -d '{"email":"alice-1@example.test","password":"correct-horse-battery-staples"}'
```

**Expected.** 200 and an API key you can send as Bearer to whoami. Repeated `POST`s from the same client are throttled. When the peer is a trusted proxy, `X-Forwarded-For` selects the throttle bucket (AT-ENV-022).

**Negative.** Wrong password returns the same indistinct error as sign-in.

### AT-HTTP-AUTH-010 Refresh and exchange

**Preconditions.** Session cookie and a live `crt_` key. Optional `TOKEN_SIGNING_KEY` and `ACCESS_TOKEN_TTL_SECONDS`.

**Steps.**

```sh
curl -sS -D- -b /tmp/cj -X POST "$BASE/api/auth/refresh"
curl -sS -D- -X POST "$BASE/api/auth/exchange" -H "Authorization: Bearer $CRT"
```

**Expected.** Refresh with the session cookie and no Bearer returns 200 and a new `meta.accessToken` different from the sign-in token. Exchange with `Authorization: Bearer crt_…` returns 200 and `meta.accessToken`. Whoami with that PASETO and no cookie is 200.

**Negative.** After the API key is revoked, a PASETO minted from it returns 401. Banning the user or bumping `token_version` (disable does this) makes outstanding PASETOs return 401 on `/api` and `/v1`. A still-valid opaque `crt_` key continues to work through the hash lookup while you are migrating callers off PASETO.

### AT-HTTP-AUTH-011 Access-token cookie

**Preconditions.** Sign-in response.

**Steps.** Inspect `Set-Cookie` on sign-in.

**Expected.** `charter_access_token` may be set. `Max-Age` tracks `ACCESS_TOKEN_TTL_SECONDS` (default 900). The value starts with `v4.local.`.

**Negative.** Prefer `Authorization: Bearer` for `/v1`. Do not require the cookie to be present if the JSON `meta.accessToken` is present and whoami accepts it.

### AT-HTTP-AUTH-012 OAuth authorize

**Preconditions.** Both `AUTH_GOOGLE_CLIENT_ID` and `AUTH_GOOGLE_CLIENT_SECRET` set, or the GitHub pair. Otherwise the case is `blocked`.

**Steps.**

```sh
curl -sS -D- -o /dev/null "$BASE/api/auth/oauth/google/authorize"
```

**Expected.** 302 to the provider authorize URL. `Set-Cookie` carries OAuth state. The cookie value is encrypted, not a readable signed blob. Tampering with it fails the callback.

**Negative.** Provider with only the client id set does not redirect. There is no warning in the log required by the env doc. Record whether the route is 404.

### AT-HTTP-AUTH-013 OAuth callback links and denies safely

**Preconditions.** A mock or a real provider. Cookbook `oauth_google_flows`.

**Steps.** Complete a callback with a valid `code` and `state`. Repeat with `error=access_denied`. Race two identical callbacks. Send Google's state to `/api/auth/oauth/github/callback`.

**Expected.** Success sets the session cookie. If the email already belongs to a password user, the accounts link rather than duplicating the user. `error=access_denied` renders a safe error page and does not reflect the query string as HTML. Two parallel identical callbacks create one user row. A state minted for the other provider is rejected.

**Negative.** `GET …/callback?code=any&state=tampered-state` is an error.

### AT-HTTP-AUTH-014 Cookie flags

**Preconditions.** A completed sign-up or OAuth callback.

**Steps.** Read `Set-Cookie` attributes.

**Expected.** Session cookie is `HttpOnly`. `Secure` is set when the bind is not loopback or `APP_ENV` is production.

**Negative.** On `http://127.0.0.1` with `APP_ENV` unset, `Secure` is absent so a browser will store the cookie. That is the local default, not a missing flag.

## HTTP data plane

JSON:API for every enabled resource. Prefer `Content-Type: application/vnd.api+json` and `Accept: application/vnd.api+json`. Paths from [REST API](https://charterapp.dev/docs/rest-api/):

| Method | Path | Success |
| --- | --- | --- |
| GET | `/v1/{resource}` | 200 list, or SSE when Accept prefers `text/event-stream` |
| POST | `/v1/{resource}` | 201 |
| GET | `/v1/{resource}/{id}` | 200, or SSE |
| PUT | `/v1/{resource}/{id}` | 200 |
| PATCH | `/v1/{resource}/{id}` | 200 |
| DELETE | `/v1/{resource}/{id}` | 204 |
| POST | `/v1/{resource}/import` | 202 when accepted |

Unknown resource name is 404. Soft-deleted ids are 404 on show and absent from lists. List defaults: `_limit` 100 (max 1000), `_offset` 0 (max 100000). `meta` on a list includes `limit`, `offset`, `total`, `pages`, and `currentPage`.

Operators on `field__op`: `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `nin`, `is_null`, `is_not_null`. Text operators require `searchable` and a text type: `like`, `ilike`, `contains`, `starts_with`, `ends_with`. `is_null` and `is_not_null` take `true` or `1` only. There is no `?q=` search.

Homes fixture for the property cases. Scratch `posts` for cases that need a grant you control. Deeper row-filter notes live in the cookbook under "Row filter parity". Re-run those as the AT-HTTP-V1-ROW cases. Do not invent a status when the cookbook only says the two paths agree. Assert list and show agree, and record the status you got.

### AT-HTTP-V1-001 List authorization

**Preconditions.** Homes imported. Three principals: anonymous or `public`, `user`, and `agent`.

**Steps.**

```sh
curl -sS -D- "$BASE/v1/properties" -H "Authorization: Bearer $CRT"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/v1/not-a-real-resource"
```

**Expected.** 200 and only rows and fields that role's `read` permission allows. `users` in homes is read-only. Unknown resource is 404.

**Negative.** A role with no `read` permission is 403, not an empty 200, when the resource exists and the caller is authenticated. Confirm against a scratch resource that has no grant for that role (cookbook `widgets_no_perms`).

### AT-HTTP-V1-002 Show and sparse fieldsets

**Preconditions.** A property id the caller can read.

**Steps.**

```sh
curl -sS "$BASE/v1/properties/$ID" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?fields=title,price" -H "Authorization: Bearer $CRT"
```

**Expected.** Show returns one resource object. `fields` limits attributes to that subset intersected with the permission allow-list. A name in `fields` that the permission does not allow is omitted, not returned and not a 500.

**Negative.** `fields` cannot be used to read a forbidden attribute. Compare a `public` response with an `agent` response on homes if their allow-lists differ. Record the difference.

### AT-HTTP-V1-003 Create

**Preconditions.** `agent` (or scratch `user` create grant) with `title` allowed. Homes `title` has `minLength` 3.

**Steps.**

```sh
curl -sS -D- -X POST "$BASE/v1/properties" \
  -H "Authorization: Bearer $AGENT" \
  -H 'Content-Type: application/vnd.api+json' \
  -d '{"data":{"type":"properties","attributes":{"title":"Oak","price":100000,"bedrooms":2,"bathrooms":1,"property_type":"house","address":"1 Main","city":"Town","state":"CA","zip_code":"94110"}}}'
curl -sS -D- -X POST "$BASE/v1/properties" \
  -H "Authorization: Bearer $AGENT" \
  -H 'Content-Type: application/vnd.api+json' \
  -d '{"data":{"type":"properties","attributes":{"title":"No"}}}'
```

**Expected.** Valid create is 201, body `data.type` is `properties`, `data.id` is a UUID, attributes echo writable fields. Relation ids, when present, are inside `attributes`. The 201 body has no `relationships` and no `included`. Homes `status` defaults to `active` when omitted.

**Negative.** `title` shorter than 3 characters is 422. A role without `create` is 403. `public` create on properties is 403.

### AT-HTTP-V1-004 Pagination, sort, and meta

**Preconditions.** Several properties.

**Steps.**

```sh
curl -sS "$BASE/v1/properties?_limit=2" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?_limit=2&_offset=2" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?_limit=5000" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?_sort=price" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?_sort=-price" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?status__eq=active&_limit=1" -H "Authorization: Bearer $CRT"
```

**Expected.** Pages honor `_limit` and `_offset`. `_limit=5000` is capped at 1000. `_sort` is one sortable field. A leading `-` sorts descending. `meta.limit` is the applied limit. An empty page is 200 with an empty `data` array, not 404. Show of a missing id is 404.

**Negative.** `_sort` on a field that is not sortable is 400. `_offset` above 100000 is 400. Record `errors[].code`.

### AT-HTTP-V1-005 Text and comparison filters

**Preconditions.** Homes rows with varied `address` and `title`. `address` and `title` are searchable.

**Steps.** Run the cookbook `address_text_filter_variants` queries:

```sh
curl -sS "$BASE/v1/properties?address__contains=main" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?address__ilike=%25main%25" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?address__like=%25main%25" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?address__starts_with=456" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?address__ends_with=Ave" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?address__contains=50%25" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?title__ilike=%25birch%25" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties?price__gte=750000&_sort=price" -H "Authorization: Bearer $CRT"
```

**Expected.** `contains`, `starts_with`, and `ends_with` match case-insensitively and treat `%` in the value as a literal. `like` and `ilike` pass the pattern through, so `%25` is a wildcard. `price__gte` returns only prices greater than or equal to 750000, sorted by price.

**Negative.** A text operator on a field that is not searchable is 400. A comparison operator on a text field is the supported path. A wrong-typed `in` list is 400, not 500 (AT-HTTP-V1-ROW-016).

### AT-HTTP-V1-006 Patch and put

**Preconditions.** A property the caller can update.

**Steps.**

```sh
curl -sS -D- -X PATCH "$BASE/v1/properties/$ID" \
  -H "Authorization: Bearer $AGENT" \
  -H 'Content-Type: application/vnd.api+json' \
  -d '{"data":{"type":"properties","id":"'"$ID"'","attributes":{"title":"Oak House"}}}'
curl -sS -D- -X PUT "$BASE/v1/properties/$ID" \
  -H "Authorization: Bearer $AGENT" \
  -H 'Content-Type: application/vnd.api+json' \
  -d '{"data":{"type":"properties","id":"'"$ID"'","attributes":{"title":"Oak House 2","price":100000,"bedrooms":2,"bathrooms":1,"property_type":"house","address":"1 Main","city":"Town","state":"CA","zip_code":"94110"}}}'
```

**Expected.** PATCH changes only the sent attributes and returns 200. PUT replaces writable fields and returns 200. Fields the permission cannot write stay at their previous values (cookbook `put_preserves_unwritable_fields`). Verify with GET.

**Negative.** Validation failure is 422. Wrong role is 403. The row is unchanged after a rejected write.

### AT-HTTP-V1-007 Delete is soft

**Preconditions.** A row the caller can delete, and one they cannot.

**Steps.**

```sh
curl -sS -D- -X DELETE "$BASE/v1/properties/$ID" -H "Authorization: Bearer $AGENT"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/v1/properties/$ID" -H "Authorization: Bearer $AGENT"
```

**Expected.** DELETE is 204. Later GET is 404. The row is absent from list. A role without `delete` is 403 and the row remains.

**Negative.** DELETE of an unknown id is 404. Repeat DELETE of the same id is 404.

### AT-HTTP-V1-008 Read-only resource

**Preconditions.** Homes `users`, or scratch with `readOnly = true` and write permissions still present.

**Steps.** `GET /v1/users` and `POST /v1/users` with a role that has read. If you also granted create on that read-only resource, POST anyway.

**Expected.** GET list and show are 200 when `read` is granted. POST, PATCH, PUT, and DELETE are 403 even when a matching permission row exists.

**Negative.** Disabling the resource (`charter resources disable`) makes `/v1/{name}` fail after the lookup cache refreshes (up to 60 seconds for the CLI path). Registry updates that disable a resource are visible without a restart (cookbook `metadata_cache_invalidation`). Record the delay you observed for the CLI path.

### AT-HTTP-V1-009 Import CSV

**Preconditions.** `agent` or a role whose permission action is `import` on that resource. Config import is the way to grant `import`. A running worker (`serve` default, or `charter work`). CSV at most 25 MiB. At most 50,000 rows.

**Steps.**

```sh
curl -sS -D- -X POST "$BASE/v1/properties/import?action=preview" \
  -H "Authorization: Bearer $AGENT" \
  -H 'Content-Type: text/csv' \
  --data-binary @/tmp/properties.csv
curl -sS -D- -X POST "$BASE/v1/properties/import?action=import" \
  -H "Authorization: Bearer $AGENT" \
  -H 'Content-Type: text/csv' \
  --data-binary @/tmp/properties.csv
```

**Expected.** `action=preview` validates and does not enqueue a commit. `action=import` returns 202 and a worker later inserts the rows. GET shows them after the job runs. Owner and user columns in the file must be explicit. A token claim is not written in for you (cookbook `import_requires_explicit_user_id_with_no_token_claim_injection`).

**Negative.** A role without `import` is 403 (favorites import in the cookbook). Invalid rows are validation errors. A body over 25 MiB is 413. More than 50,000 rows is rejected by row count without a per-row round trip. Rows that would land outside the caller's row scope are rejected and nothing from that batch is committed.

### AT-HTTP-V1-010 Include

**Preconditions.** Homes favorites linked to properties, properties with `listed_by`.

**Steps.**

```sh
curl -sS "$BASE/v1/properties?include=listed_by" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/properties/$ID?include=listed_by" -H "Authorization: Bearer $CRT"
curl -sS "$BASE/v1/favorites?include=property_id.listed_by" -H "Authorization: Bearer $CRT"
```

**Expected.** List and show add `relationships` and `included` only when `include` is set. The key is `relations.name` or the field name. To-one `data` is one `{type,id}` or null. To-many `data` is an array of those objects. Duplicate include keys are tolerated. `fields` and `include` can be combined. Dotted paths walk a to-one, depth 3. A path under a to-many is rejected.

**Negative.** After you revoke read on the included target, the sideload does not leak that target's attributes (cookbook `include_target_becomes_unreadable` and `include_sideload_hides_a_target_row_the_role_cannot_read`). Included rows stay inside the related resource's read scope. A live `GET ?include=` matches the docs example for that resource.

### AT-HTTP-V1-011 Service-account bearer on `/v1`

**Preconditions.** Service account role that can read properties, plus an owner-scoped resource. Key from AT-CLI-SA-001.

**Steps.** `GET /api/auth/whoami` and `GET /v1/properties` with the service key. Read and delete a note the account does not own.

**Expected.** Whoami is 200. Properties follow the role grant. Owner scope hides other owners' rows (404 on show, absent from list).

**Negative.** Disable or delete the account. The next call is 401.

### AT-HTTP-V1-012 Error document

**Preconditions.** Homes imported.

**Steps.** Provoke one error of each class and record `errors[].code` and the HTTP status.

| Trigger | Status you should see |
| --- | --- |
| Unknown resource | 404 |
| Bad JSON:API body | 400 or 422. Record which, and the code |
| Filter value of the wrong type (`level__in` with a non-array) | 400 |
| Unique or check constraint | 409 with a stable code |
| Forbidden action | 403, code `forbidden` |
| Missing credentials on a private resource | 401, code `unauthenticated` |

**Expected.** Content-Type is `application/vnd.api+json`. The body is `{ "errors": [ ... ] }`. Codes match the data-plane contract in the cookbook (`data_plane_error_contract`, `data_plane_constraint_error_contract`). A constraint failure uses the same code family the CLI maps to `db.conflict`, `db.check_violation`, and `db.foreign_key_violation`.

**Negative.** A 500 with a stack trace or a database detail that names another user's row is a failure of this case.

### AT-HTTP-V1-ROW-001 Number `gte` agrees on list and show

**Preconditions.** Scratch resource with a number field, a row filter `gte` on that field, and two rows (one below the threshold, one at or above). Cookbook `gte_on_a_number_field_does_not_match_a_smaller_value_in_either_path`.

**Steps.** `GET /v1/{resource}` and `GET /v1/{resource}/{id}` for both rows.

**Expected.** The smaller value is absent from the list and 404 on show. The larger value is on the list and 200 on show.

**Negative.** Do not accept a list that hides the row while show returns it, or the reverse.

### AT-HTTP-V1-ROW-002 Number `eq` is type-strict

**Preconditions.** Number field. Cookbook `eq_on_a_number_field_does_not_match_a_string_of_the_same_digits`.

**Steps.** Store numeric `10`. Filter with the number and with the string `"10"` if the permission or query lets you express both.

**Expected.** The number matches. The digit string does not match the number. List and show agree.

**Negative.** A match on the string is a failure.

### AT-HTTP-V1-ROW-003 `neq` and `nin` hide an absent field

**Preconditions.** One row missing the scoped key, one row with a value outside the set. Cookbook `neq_hides_a_row_whose_scoped_field_is_absent_in_both_paths` and `nin_hides_a_row_whose_scoped_field_is_absent_in_both_paths`.

**Steps.** List and show both rows.

**Expected.** The absent key is hidden for both `neq` and `nin`. List and show agree.

**Negative.** Showing the absent row is a failure.

### AT-HTTP-V1-ROW-004 `is_null` and `is_not_null`

**Preconditions.** One row with the key absent, one with JSON null, one with a real value. Query form uses `field__is_null=true` or `=1`.

**Steps.** List and show under each operator.

**Expected.** `is_null` matches both an absent key and JSON null. `is_not_null` matches only a present non-null value. List and show agree.

**Negative.** `is_null=false` is not a negation. Use `is_not_null`.

### AT-HTTP-V1-ROW-005 Remaining operators agree

**Preconditions.** Cookbook `the_remaining_operators_agree_between_index_and_show`. Cover `eq`, `neq`, `gt`, `lt`, `lte`, `in` on a field the permission scopes.

**Steps.** For each operator, list and show a matching id and a non-matching id.

**Expected.** List membership and show status agree for every operator.

**Negative.** Any split between list and show fails the case.

### AT-HTTP-V1-ROW-006 Claim filter is the caller

**Preconditions.** Permission filter `{"field":"owner_id","operator":"eq","claim":"id"}`. Two users, each with a row.

**Steps.** As user A, list, show A's id, show B's id, PATCH B's id.

**Expected.** A sees only A's rows. B's id is 404 on show (or 403 if the build returns forbidden without confirming existence). A cannot PATCH, PUT, or DELETE B's row. The same rule holds for Resource MCP.

**Negative.** `admin_since` on A does not bypass this data-plane filter (cookbook `admin_since_does_not_bypass_owner_row_filters`).

### AT-HTTP-V1-ROW-007 Create and patch cannot leave the scope

**Preconditions.** Same owner filter, plus a create grant.

**Steps.** POST a row whose `owner_id` is the other user, unless a check overwrites it. PATCH your row's `owner_id` to the other user.

**Expected.** A create that would be invisible to the caller is rejected and no row remains. A check that sets `owner_id` from `claim: "id"` overwrites the client value and the insert succeeds as the caller. A patch that moves the row out of scope is rejected and the stored row is unchanged.

**Negative.** A successful patch that strands the row outside the caller's filter is a failure.

### AT-HTTP-V1-ROW-008 Unknown field and bad datetime literals

**Preconditions.** Cookbook cases for a filter on a field the resource does not have, a datetime row scope, a junk datetime value, and a permission literal that is not a timestamp.

**Steps.** List and show.

**Expected.** An unknown field matches nothing. Datetime scopes compare as timestamps on list and show. An unreadable datetime value in a row is skipped, not a 500. An unreadable timestamp literal in the permission matches nothing, not a 500. Public query datetime filters compare as timestamps and reject unreadable values with 400.

**Negative.** Any 500 in this set is a failure.

### AT-HTTP-V1-ROW-009 Authenticated caller does not inherit anonymous

**Preconditions.** Resource with a `public` read grant and `allow_anonymous_access`. A signed-in user with no role.

**Steps.** GET as anonymous. GET as the role-less user.

**Expected.** Anonymous may read. The authenticated role-less user receives 403.

**Negative.** A 200 for the role-less user is a failure.

## HTTP relations

Use a scratch registry. Shapes are in [Resources](https://charterapp.dev/docs/resources/). Grant `read` and the write action on both sides before you call the case a pass. Include depth and to-many path rules are in AT-HTTP-V1-010.

### AT-HTTP-REL-001 Many-to-one

**Preconditions.** Field `author_id`, `relations = { resource = "users", type = "many-to-one", name = "author" }`.

**Steps.** POST `/v1/posts` with `attributes.author_id` set to a real user id, then to a random UUID. GET the post with and without `?include=author`.

**Expected.** The stored attribute is a UUID string. Include adds `relationships.author.data` as one `{type,id}` or null. An unknown target UUID is rejected. A write body that uses `relationships` instead of `attributes` is rejected.

**Negative.** Omitting `author_id` when the binding is required is 422.

### AT-HTTP-REL-002 One-to-one uniqueness

**Preconditions.** `profile_id` with `type = "one-to-one"`.

**Steps.** Point two posts at the same profile id.

**Expected.** The first write succeeds. The second is 409 (unique). Include works the same way as many-to-one.

**Negative.** A second successful link to the same target is a failure.

### AT-HTTP-REL-003 One-to-many rewrite and steal

**Preconditions.** Parent field `posts` with `type = "one-to-many"` aimed at a child resource that stores the foreign key. Two parents. One child owned by parent A.

**Steps.** PUT parent A with `attributes.posts` set to `[child]`. PUT parent B with the same child id.

**Expected.** Parent A's array contains the child. Parent B's write is rejected (steal). GET hydrates the id array from rows the caller can read on the child resource. An empty visible set is `[]`, and the key is still present when the role may read the field.

**Negative.** A successful steal that moves the child without an allowed detach is a failure.

### AT-HTTP-REL-004 Many-to-many sync

**Preconditions.** Field `tags`, `type = "many-to-many"`. Two tags. Optional self-relation if you need both directions.

**Steps.** PUT the post with `attributes.tags` set to both ids, then to one id. GET from the tag side if the relation is visible there.

**Expected.** The array replaces the link set the caller can see. Hidden members the caller cannot read stay linked (the write must not detach them). A self many-to-many is visible from both ends. Adding an id the caller cannot read on the tag resource is rejected.

**Negative.** A PUT that drops a tag the caller could not see on GET is a failure. Export of this registry must not turn the hidden junction table into a user-facing resource (AT-CLI-EXPORT-001).

### AT-HTTP-REL-005 Include stays inside read scope

**Preconditions.** Post readable by the caller. Author or tag the caller cannot read.

**Steps.** `GET /v1/posts/{id}?include=author` and `?include=tags`.

**Expected.** The post is 200. The unreadable target is omitted from `included` and is not present as attributes. A dotted include through a denied hop stops. Depth greater than 3 is rejected.

**Negative.** Attributes of the hidden target anywhere in the body fail the case.

## HTTP registry and control plane

Operator only (`admin_since`). Toggle: `--no-registry` / `CHARTER_DISABLE_REGISTRY` returns 404 for the whole prefix. Request bodies are flat JSON. Responses are JSON:API (`type` such as `resources`). `{resource}` and `{field}` accept a UUID or a name.

| Methods | Path |
| --- | --- |
| GET, POST | `/registry/resources` |
| GET, PATCH, DELETE | `/registry/resources/{resource}` |
| GET, POST | `/registry/resources/{resource}/fields` |
| GET, PATCH, DELETE | `/registry/resources/{resource}/fields/{field}` |
| GET, POST | `/registry/fields` |
| GET, PATCH, DELETE | `/registry/fields/{id}` |
| GET, POST | `/registry/permissions` |
| GET, PATCH, DELETE | `/registry/permissions/{id}` |
| GET, POST | `/registry/webhooks` |
| GET, PATCH, DELETE | `/registry/webhooks/{id}` |
| GET | `/registry/ledger` |
| GET | `/registry/ledger/{id}` |

`GET /api/admin/whoami` is also operator-only.

### AT-HTTP-REG-001 Admin gate

**Preconditions.** A non-operator session and an operator Bearer. Cookbook `metadata_admin_gate` and `control_plane_gate_behaviors`.

**Steps.**

```sh
curl -sS -o /dev/null -w '%{http_code}\n' -b /tmp/cj "$BASE/registry/resources"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/registry/resources" -H "Authorization: Bearer $ADMIN"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/api/admin/whoami" -H "Authorization: Bearer $ADMIN"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/api/admin/whoami" -H "Authorization: Bearer $CRT"
```

**Expected.** Non-operator cookie or key is 401 on `/registry/resources` and on `/api/admin/whoami`, including when `users.role` is `admin` and `admin_since` is null. Operator Bearer is 200. A banned operator is 401.

**Negative.** `--no-registry` makes `/registry/resources` 404 even for the operator. `/api/admin/whoami` stays mounted.

### AT-HTTP-REG-002 Resource CRUD

**Preconditions.** Operator Bearer.

**Steps.** POST `/registry/resources` with a flat body for a new name, GET the collection, GET by name, PATCH `description` or `enabled`, DELETE the resource.

**Expected.** Create returns a JSON:API resource. GET by name or id returns it. PATCH updates the attributes you sent. DELETE removes the registry row and the data table. A second create with the same name conflicts.

**Negative.** A name with the reserved `metadata_` prefix is rejected. A non-operator POST is 401.

### AT-HTTP-REG-003 Field CRUD and attach

**Preconditions.** Operator. Cookbook `resource_field_binding_lifecycle`.

**Steps.** POST `/registry/fields` with `name` and `type`. POST `/registry/resources/posts/fields` with the field id or name and binding flags (`required`, `sortable`, `searchable`, `unique`). PATCH the binding. DELETE the binding. DELETE the field definition only after detach.

**Expected.** The field is unusable on `/v1` until attached. Binding flags match the CLI attach flags. Detach leaves the definition. Delete of a still-bound definition fails.

**Negative.** Attach of an unknown field name is 404. Changing a field's type while it is bound is rejected, matching the CLI.

### AT-HTTP-REG-004 Permissions

**Preconditions.** Operator. Resource and fields exist.

**Steps.** POST `/registry/permissions` for `posts` / `user` / `read` with a non-empty `fields` array. GET the collection. PATCH `fields`. DELETE the row. Then POST an action of `import`.

**Expected.** The grant is visible to the next `/v1` request without a restart (cookbook `metadata_cache_invalidation`). Empty `fields` grants nothing visible.

**Negative.** `import` is rejected by the same allow-list as `charter permissions create`. Grant `import` through `import config` when you need AT-HTTP-V1-009.

### AT-HTTP-REG-005 Webhooks and the attempt cap

**Preconditions.** Operator. Cap is 20 (`MAX_WEBHOOK_ATTEMPTS`).

**Steps.** POST `/registry/webhooks` with `retryConfig.maxAttempts` set to 21, then to 20. PATCH the URL. DELETE the row.

**Expected.** 21 is 422. 20 is accepted (201 or 200; record which). PATCH changes the URL used by later deliveries. Config import and this handler share the same cap.

**Negative.** A non-operator POST is 401.

### AT-HTTP-REG-006 Ledger is read-only

**Preconditions.** Operator. At least one audited write (a registry create or a CLI mutation).

**Steps.**

```sh
curl -sS "$BASE/registry/ledger?_limit=10&_offset=0" -H "Authorization: Bearer $ADMIN"
curl -sS -X POST "$BASE/registry/ledger" -H "Authorization: Bearer $ADMIN" -d '{}'
```

**Expected.** GET returns 200 with audit rows. Filters `action` and `subject_id` narrow the list. `_limit` defaults and clamps like the data plane (max 1000). GET by id returns one row. POST is 404 or 405. There is no client write API.

**Negative.** A non-operator GET is 401. Appending is internal. Idempotency of append is a library behavior, not a route. Skip the cookbook's in-process append case.

## HTTP docs and discovery

Run this group on every pass, after the registry you care about is loaded. Disabled resources must not appear.

### AT-HTTP-DOCS-001 Docs pages

**Preconditions.** Docs enabled (default). Homes or scratch imported. Custom resources enabled.

**Steps.**

```sh
curl -sS -D- "$BASE/docs"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/docs/properties"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/docs/does-not-exist"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/docs/registry/resources"
curl -sS -D- "$BASE/docs/metadata/resources"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/docs/assets/try.js"
```

**Expected.** `GET /docs` is 200 HTML and names each enabled custom resource. It does not name a disabled one. `GET /docs/{resource}` is 200 for an enabled resource and 404 for a disabled or unknown name. `GET /docs/registry/resources` is 200. `GET /docs/metadata/resources` is 301 to `/docs/registry/resources`. Assets under `/docs/assets/` return 200. Docs examples for create, replace, and update keep relation ids in `attributes` and omit `relationships` and `included`. List and fetch examples include `relationships` when they show include. To-many `data` is an array of `{type,id}`.

**Negative.** `CHARTER_DISABLE_DOCS=true` makes `/docs` and `/docs/assets/try.js` 404.

### AT-HTTP-DOCS-002 OpenAPI and the catalog

**Preconditions.** OpenAPI enabled. Operator key for the registry query.

**Steps.**

```sh
curl -sS -D- "$BASE/openapi.json"
curl -sS -D- "$BASE/openapi.yaml"
curl -sS -D- "$BASE/openapi.json?registry=true"
curl -sS -D- "$BASE/openapi.json?registry=true" -H "Authorization: Bearer $ADMIN"
curl -sS -D- "$BASE/.well-known/api-catalog"
curl -sS -D- -X HEAD "$BASE/.well-known/api-catalog"
```

**Expected.** `/openapi.json` is 200 `application/json`, OpenAPI 3.1, paths for enabled resources, no `/registry/` paths. `/openapi.yaml` is 200 `text/yaml` with the same paths. `?registry=true` without an operator is 401. With an operator it is 200 and includes `/registry/` paths. Role name `admin` without `admin_since` is still 401. The catalog is a linkset pointing at the two documents. `GET` and `HEAD /.well-known/api-catalog` both return `Link: </.well-known/api-catalog>; rel="api-catalog"`. HEAD has an empty body. To-one schemas are UUID strings. To-many schemas are arrays of UUID strings, on the write request and the response, with `x-charter-relation`. Verbs match permissions: no create on a read-only resource, no path for a disabled resource.

**Negative.** `--no-openapi` makes `/openapi.json`, `/openapi.yaml`, and `/.well-known/api-catalog` 404.

### AT-HTTP-DOCS-003 LLM text files

**Preconditions.** LLMs endpoints enabled.

**Steps.**

```sh
curl -sS -D- "$BASE/llms.txt"
curl -sS -D- "$BASE/llms-full.txt"
```

**Expected.** Both return 200 and describe the live API, including enabled resources.

**Negative.** `CHARTER_DISABLE_LLMS=true` makes both 404. Disabling docs does not by itself disable these routes. Disabling OpenAPI does not either. Each toggle is independent (AT-ENV-015).

### AT-HTTP-DOCS-004 Try-it prep

**Preconditions.** Docs enabled. Cookbook `docs_and_openapi_enabled` mentions `POST /docs/prepare`.

**Steps.**

```sh
curl -sS -D- -X POST "$BASE/docs/prepare"
```

**Expected.** Record the status. A 200 or a redirect that the docs page uses to prepare try-it is a pass when the HTML page can then call `/v1`. A 404 while `/docs` itself is 200 is a failure.

**Negative.** With docs disabled, this path is 404 along with `/docs`.

## HTTP realtime

Server-Sent Events (SSE) use the same paths as JSON:API. `Accept: text/event-stream` selects the stream. Omitted Accept, `*/*`, or `application/vnd.api+json` stays JSON. Permissions, row scope, field projection, and list filters match a normal GET. Details: [Realtime](https://charterapp.dev/docs/realtime/).

### AT-HTTP-RT-001 List stream snapshot

**Preconditions.** A resource the caller can read. At least one row. `curl -N` so the client does not buffer.

**Steps.**

```sh
curl -N "$BASE/v1/posts" \
  -H "Authorization: Bearer $CRT" \
  -H 'Accept: text/event-stream'
```

**Expected.** Status 200, `Content-Type: text/event-stream`, `Cache-Control: no-cache`. The first event is `event: snapshot`. Its `data:` is the same JSON:API document a normal GET would return, including `meta` for a list. Comment keepalives arrive about every 15 seconds.

**Negative.** A caller who would get 403 on GET gets that error instead of a snapshot of hidden rows.

### AT-HTTP-RT-002 Lifecycle events

**Preconditions.** The stream from AT-HTTP-RT-001 still open. A second client that can create, patch, put, and delete.

**Steps.** POST a row, PATCH it, PUT it, DELETE it.

**Expected.** The stream receives `posts.created`, `posts.updated`, `posts.replaced`, and `posts.deleted`. `data:` matches the webhook envelope (`event`, `resource`, `id`, `before`, `after`, `actor`, `trace`). The SSE `id:` is the record UUID. A show stream (`GET /v1/posts/{id}`) receives events for that id only. After `posts.deleted`, the id leaves the stream.

**Negative.** A change whose `before` and `after` are both outside the caller's filters is not delivered with attribute values. If either side matches, the event is sent and the out-of-scope side is null.

### AT-HTTP-RT-003 Reconnect and process locality

**Preconditions.** One `charter serve` or `charter dev` process.

**Steps.** Disconnect, reconnect with `Last-Event-ID` set to a previous SSE id. Write a row through a different process that does not share this listener, if you have one.

**Expected.** Reconnect starts with a new snapshot. Charter does not replay from `Last-Event-ID`. Streams are process-local. Resource MCP writes on that same process appear on the stream. Writes handled by another process do not.

**Negative.** Do not fail the case for a missing replay. Replay is not part of the product.

## Permissions and RBAC

Layers, in order: authentication (cookie, `crt_`, PASETO), operator mark (`admin_since`), role string (`users.role`, comma-separated, default `CHARTER_DEFAULT_ROLE`), permission row `(resource, role, action)` with `fields`, optional `filters`, optional `checks`. Actions: `create`, `read`, `update`, `delete`, `import`. Resource flags `enabled`, `read_only`, and `allow_anonymous_access` apply on top. Org membership roles are a separate Pro system (AT-PRO-004).

Use three principals on one resource: an operator, role A, and role B. The QA skill asks for this shape so a filter bug cannot hide behind a single key.

### AT-RBAC-001 Action matrix

**Preconditions.** Scratch widgets: `widgets_read_ok` (read only), `widgets_no_perms` (no grants), `widgets_update_ok`, `widgets_no_update`, `widgets_delete_ok`, `widgets_no_delete`. Cookbook `permission_matrix`.

**Steps.** GET, PATCH, and DELETE each as the granted role and as a role missing that action.

**Expected.** Granted read is 200. No permission is 403. Granted update and delete succeed. The sibling resource without that action is 403.

**Negative.** A 200 on the no-permission resource is a failure. Operator `admin_since` does not skip this matrix on `/v1`.

### AT-RBAC-002 Field allow-lists differ by role

**Preconditions.** Role A may read `title`. Role B may read `title` and `price`.

**Steps.** GET the same id with both keys. POST or PATCH `price` as role A.

**Expected.** The responses differ by the allow-list. Role A's write of `price` is 422 or 403 and the stored `price` is unchanged.

**Negative.** Role A receiving `price` in the JSON is a failure.

### AT-RBAC-003 Checks overwrite client values

**Preconditions.** Create permission with `checks` `[{"field":"owner_id","operator":"eq","claim":"id"}]`.

**Steps.** POST `owner_id` set to someone else's UUID.

**Expected.** The stored `owner_id` is the caller. A literal check (`"value": "pending_review"`) writes that literal over the client value. Service-account callers resolve `claim: "service_account_id"` when the check says so.

**Negative.** A stored value equal to the foreign UUID the client sent is a failure.

### AT-RBAC-004 Permission edits apply on the next request

**Preconditions.** A running server. Operator key and a user key.

**Steps.** `GET /v1/posts` as the user (403 or a short field list). POST `/registry/permissions` to grant read of `title`. GET again immediately. Revoke. GET again.

**Expected.** The second GET sees the new grant with no restart. The third GET loses it. CLI `resources enable` and `disable` may lag up to 60 seconds. Do not confuse that cache with permission rows.

**Negative.** A grant that never appears until restart is a failure of the registry path.

### AT-RBAC-005 Multi-role string

**Preconditions.** A user with `users.role` set to `user,agent` if your build stores comma-separated roles. Confirm with `charter users view`.

**Steps.** Call a resource granted only to `agent` and one granted only to `user`.

**Expected.** Both succeed when the product splits the role string. If `users view` shows a single opaque string and only one side works, record that as the actual behavior and file it only if the roles doc promised both.

**Negative.** Do not invent a third role. The roles doc is [Roles and permissions](https://charterapp.dev/docs/roles-and-permissions/).

### AT-RBAC-006 Disabled user and token version

**Preconditions.** A PASETO and a `crt_` key for the same user.

**Steps.** `charter users disable`. Call `/v1` with both credentials. `charter users enable`. Call again.

**Expected.** Both credentials fail while disabled. After enable, the `crt_` key works. Mint a new PASETO. An old PASETO from before the disable stays rejected if `token_version` moved.

**Negative.** A disabled user's successful `/v1` call is a failure.

## MCP Admin

Stdio: `charter mcp`. HTTP: `/mcp` on `charter serve` or `charter dev`. Server name: `charter`, or the slug of `CHARTER_API_NAME`. HTTP requires an operator. Stdio uses the database connection of the process. Record reads use `CHARTER_MCP_ROLE`. Destructive tools require `confirm: true`: `delete_field`, `delete_permission`, `delete_resource`, `delete_webhook`, `detach_field`.

There are 21 tools. `update_webhook` is not one of them.

Initialize (HTTP sketch, operator Bearer, `Host` allowed):

```sh
curl -sS -D- -X POST "$BASE/mcp" \
  -H "Authorization: Bearer $ADMIN" \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2026-07-28","capabilities":{},"clientInfo":{"name":"accept","version":"0"}}}'
```

Follow the server's `mcp-session-id` header on later calls. Then `tools/list` and `tools/call`.

### AT-MCP-ADMIN-001 Tool list is the 21 names

**Preconditions.** Operator HTTP session or stdio client. MCP enabled.

**Steps.** `tools/list`.

**Expected.** Exactly these names:

`attach_field`, `create_field`, `create_resource`, `create_webhook`, `delete_field`, `delete_permission`, `delete_resource`, `delete_webhook`, `detach_field`, `get_record`, `get_user`, `get_webhook`, `grant_permission`, `list_records`, `list_resource_fields`, `list_users`, `update_field`, `update_permission`, `update_resource`, `update_resource_field`.

Each tool has a description and an output schema.

**Negative.** `update_webhook`, `create_record`, `update_record`, and `delete_record` are absent. A non-operator `POST /mcp` is 401. `--no-mcp` makes `/mcp` 404.

### AT-MCP-ADMIN-002 `get_record` and `list_records`

**Preconditions.** `CHARTER_MCP_ROLE=user` with read on `posts`. One row.

**Steps.** `tools/call` `list_records` with `{"table":"posts","limit":10}` and `get_record` with `{"table":"posts","id":"<uuid>"}`.

**Expected.** `list_records` returns `table`, `returned`, `limit`, `offset`, `has_more`, and `records`. Default limit 100, clamp 1000. `get_record` returns `found: true` and `record` with `id`, `created_at`, `updated_at`, and `data`. A missing or soft-deleted id returns `found: false` and `record: null`, not a protocol error. Fields outside the role's allow-list are absent.

**Negative.** Unset `CHARTER_MCP_ROLE` refuses both tools. A claim filter matches nothing (`returned: 0`, or `found: false`). Compare with `GET /v1/posts` as a real user who owns the row. Those two results may differ. That difference is the product rule.

### AT-MCP-ADMIN-003 Resource tools

**Preconditions.** Operator session.

**Steps.** Call `create_resource` for `mcp_notes`, `update_resource` to set a description, `delete_resource` with `confirm: false`, then `confirm: true`.

**Expected.** Create provisions the table. Update changes metadata. `confirm: false` on delete does not drop the table. `confirm: true` drops the resource, its bindings, its permissions, and its data table.

**Negative.** A duplicate name is a tool error, not a second table.

### AT-MCP-ADMIN-004 Field tools

**Preconditions.** `mcp_notes` still exists, or recreate it.

**Steps.** `create_field` (`name`, `field_type`), `list_resource_fields`, `attach_field`, `update_resource_field`, `update_field`, `detach_field` with `confirm: false` then `true`, `delete_field` with `confirm: true` only after detach.

**Expected.** Attach makes the field usable. `list_resource_fields` shows the binding. Detach and delete without `confirm: true` are refused. Delete of a bound field is refused until detach.

**Negative.** `update_field` cannot rename the field. Record the error if you pass a new name.

### AT-MCP-ADMIN-005 Permission tools

**Preconditions.** Field attached.

**Steps.** `grant_permission` for role `user`, action `read`, fields `["title"]`. `update_permission` to change the field list. `delete_permission` with `confirm: false`, then `true`.

**Expected.** The next `/v1` call as `user` matches the grant. Delete without confirm leaves the row.

**Negative.** Action `import` is rejected here, same as the HTTP allow-list.

### AT-MCP-ADMIN-006 Webhook tools

**Preconditions.** A public URL.

**Steps.** `create_webhook`, `list_webhooks`, `get_webhook`, `delete_webhook` with `confirm: false`, then `true`.

**Expected.** List and get return the row. Delete without confirm leaves it. There is no `update_webhook`. Change the URL with `charter webhooks update` or `PATCH /registry/webhooks/{id}` and confirm `get_webhook` shows the new URL.

**Negative.** `maxAttempts` above 20 is a tool error.

### AT-MCP-ADMIN-007 User tools

**Preconditions.** At least one user.

**Steps.** `list_users` and `get_user` by id or email, whichever the schema requires. Read the tool's input schema from `tools/list` before the call.

**Expected.** The user is returned. Password hashes, API key plaintext, and session tokens are absent.

**Negative.** `get_user` of an unknown email is a not-found tool result, not a credential dump.

### AT-MCP-ADMIN-008 Strict protocol

**Preconditions.** `CHARTER_MCP_STRICT=true`. Restart the server or the stdio process.

**Steps.** Initialize with a protocol version older than `2026-07-28`, then with `2026-07-28`.

**Expected.** The older handshake is rejected. The current version proceeds to `tools/list`.

**Negative.** With strict left at the default false, an older client that the library still accepts may connect. Record that as pass for the default, not as a strict-mode failure.

## MCP Resource

Stdio: `charter mcp api`. HTTP: `/v1/mcp`. Server name: `charter-api` (or `{slug}-api`). Five tools: `get_record`, `list_records`, `create_record`, `update_record`, `delete_record`. Same RBAC as `/v1`, including claim filters, because the caller is a real user. `CHARTER_MCP_ROLE` is ignored.

HTTP auth is any API principal (session is not required if Bearer is present). Allowed `Host` values are `localhost`, `127.0.0.1`, `::1`, and the host of `CHARTER_BASE_URL`.

The `mcp-session-id` is bound to the user who initialized. A later Bearer whose user id differs is rejected with `Bearer principal does not match this MCP session`. When the user id matches, tools use the live Bearer actor, so a role change applies without a new session.

### AT-MCP-API-001 Five tools and no admin tools

**Preconditions.** `CHARTER_API_KEY` or operator-unrelated user key. MCP enabled.

**Steps.** Initialize and `tools/list` on `/v1/mcp`.

**Expected.** The five record names only. `create_resource` and `grant_permission` are absent.

**Negative.** A call to `create_resource` is "method/tool not found", not a schema change.

### AT-MCP-API-002 Read parity with GET

**Preconditions.** User can read `posts` / `title`. One owned row and, if the filter is claim-scoped, one row owned by someone else.

**Steps.** `get_record` and `list_records` with the same filters you would send as `field__op` on GET. MCP filter objects use `field`, `op`, optional `value`, optional `kind` (`timestamp` for RFC 3339 ranges).

**Expected.** The visible rows and fields match `GET /v1/posts` for that user. `found: false` for a soft-deleted id. Claim filters return only the caller's rows.

**Negative.** An Admin MCP result that hides claim-scoped rows is not the expected result here. Resource MCP must show the caller's own rows.

### AT-MCP-API-003 Create, update, delete

**Preconditions.** Create, update, and delete grants.

**Steps.**

```json
{"table":"posts","attributes":{"title":"from mcp"}}
{"table":"posts","id":"<uuid>","attributes":{"title":"edited"}}
{"table":"posts","id":"<uuid>"}
```

Those are the arguments for `create_record`, `update_record`, and `delete_record`.

**Expected.** Create returns `record.data.title`. Update is a partial patch. Omitted fields stay. Delete returns `deleted: true`. A second delete returns `deleted: false`. `/v1` shows the same states, including 404 after delete.

**Negative.** A role without `create` gets a tool error that says the role may not create. No row is inserted. A read-only resource rejects all three writes.

### AT-MCP-API-004 Host allowlist

**Preconditions.** `CHARTER_BASE_URL=https://api.example.test`. Server restarted.

**Steps.** POST `/v1/mcp` with `Host: api.example.test` and with `Host: evil.example`.

**Expected.** The base URL host and loopback hosts proceed to MCP (then auth). `evil.example` is 403 before tool execution.

**Negative.** Do not add the evil host to a wildcard. Fix `CHARTER_BASE_URL` instead.

### AT-MCP-API-005 Session owner

**Preconditions.** Two users, two keys, both able to read `posts`.

**Steps.** Initialize with user A's key. Capture `mcp-session-id`. `tools/call` `get_record` with user B's Bearer and A's session id.

**Expected.** The call is rejected. The message says the Bearer principal does not match this MCP session. No row is returned under B's scope on A's session.

**Negative.** Re-sending A's key on that session succeeds, and the live role is A's current role even if you changed it after initialize.

### AT-MCP-API-006 Unauthenticated and disabled MCP

**Preconditions.** None.

**Steps.** POST `/v1/mcp` with no Bearer. Then restart with `--no-mcp` and POST again.

**Expected.** No credential is 401 from `require_api_principal`. `--no-mcp` is 404 for both `/mcp` and `/v1/mcp`.

**Negative.** An anonymous `tools/call` that returns rows is a failure.

## Licensed surfaces

**License.** Run each case twice when you can: Core (no key, or a key the process rejects) and Pro (a key whose claims allow the feature, toggles off). Core pass is 404 on the route. Pro pass is the behavior below. A bad key logs that it was not accepted and leaves paid features off. The process still serves `/v1`.

Mail for production invitations is AT-ENV-028.

### AT-PRO-001 Console is absent on Core

**License.** Core, and Pro with console allowed.

**Steps.**

```sh
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/console"
curl -sS -o /dev/null -w '%{http_code}\n' "$BASE/console/sign-in"
```

**Expected.** Core: 404. Pro: 200 HTML. `CHARTER_DISABLE_CONSOLE=true` on Pro: 404.

**Negative.** A Core build that renders the console shell is a failure.

### AT-PRO-002 Console sign-in sets the session cookie

**License.** Pro.

**Preconditions.** A user with a password. The `/setup` operator has no password and cannot use this form.

**Steps.** `POST /console/sign-in` with the email and password (form body the page uses). Then `GET /console` with that cookie.

**Expected.** The response sets `charter_auth_session_token`, the same cookie as `/api/auth/sign-in/email`. Later console pages accept it.

**Negative.** Wrong password does not set the cookie.

### AT-PRO-003 Console reader versus operator

**License.** Pro. Homes imported. One operator session, one reader session (`user` or `agent`, no `admin_since`).

**Steps.** Walk the pages. Record status and whether the HTML contains the control.

| Path | Reader | Operator |
| --- | --- | --- |
| `GET /console` | overview without operator setup steps | getting-started steps present |
| `GET /console/resources` | resource list, no schema editing | resource list |
| `GET /console/resources/properties` | rows the role may read | rows the role may read |
| `POST` create on that resource | forbidden when the role lacks create | follows the same RBAC |
| `GET /console/registry/new` and `GET /console/registry/{name}` | no schema edit | schema pages |
| `POST /console/registry/new` | rejected | can define a resource and open its records |
| `GET /console/access/permissions` | absent or forbidden | page loads |
| `POST /console/access/permissions` | rejected | creates a permission |
| `GET /console/access/api-keys` | own keys only if the page allows | page loads |
| `GET /console/access/roles` | list if shown | list |
| `GET /console/access/users` | hidden | operator sees accounts |
| `GET /console/webhooks` | follow the page's operator gate | page loads |
| `GET /console/import` | follow RBAC | page loads |
| `GET /console/mcp` | page or gate, record which | page loads |
| `GET /console/monitor/audit` | operator gate | audit rows |
| `GET /console/monitor/logs` | record the body | record the body. The page may be a stub. Do not fail on empty content until you confirm it should show log lines |
| `GET /console/configure/settings` | record the gate | page loads |

**Expected.** Row filters still apply on record pages. A reader does not see another owner's rows. Sidebar groups match the product navigation (cookbook `the_sidebar_lists_the_snaapi_groups`). A non-operator POST of a schema change does not change the registry.

**Negative.** A reader who can open the permissions page and create a grant is a failure.

### AT-PRO-004 Organizations HTTP

**License.** Pro with organizations. Core: every path below is 404.

**Preconditions.** Operator key. A second user who is not an operator.

**Steps.**

```sh
curl -sS -D- -X POST "$BASE/api/orgs/" \
  -H "Authorization: Bearer $ADMIN" \
  -H 'Content-Type: application/json' \
  -d '{"name":"Acme","slug":"acme"}'
curl -sS -D- "$BASE/api/orgs/" -H "Authorization: Bearer $CRT"
curl -sS -D- "$BASE/api/orgs/$ORG" -H "Authorization: Bearer $ADMIN"
```

**Expected.** Create body is flat JSON (`name` required, `slug` optional). Response is 201 JSON:API, `type` `organization`. The creating operator becomes the org owner. `GET` and `POST /api/orgs/` succeed for an operator and 403 for a non-operator. `GET` and `PATCH /api/orgs/{org_id}` succeed for an org manager (owner or admin membership). `DELETE /api/orgs/{org_id}` succeeds for an operator. Members: `GET` and `POST /api/orgs/{org_id}/members` with `{ "email", "role" }` (`owner`, `admin`, or `member`), `PATCH` and `DELETE …/members/{user_id}` require a manager.

**Negative.** `CHARTER_DISABLE_ORGANIZATIONS=true` is 404 for the prefix even with a valid license, and invitations and SSO stay off with it.

### AT-PRO-005 Invitations

**License.** Pro with organizations and invitations. Mailer `log` is enough outside production. Production with invitations and `MAIL_MAILER=log` refuses to start (AT-ENV-028).

**Steps.**

```sh
curl -sS -D- -X POST "$BASE/api/orgs/$ORG/invitations" \
  -H "Authorization: Bearer $ADMIN" \
  -H 'Content-Type: application/json' \
  -d '{"email":"invitee@example.test","role":"member"}'
curl -sS -D- -X POST "$BASE/api/orgs/$ORG/invitations/$INV/resend" \
  -H "Authorization: Bearer $ADMIN"
curl -sS -D- -X POST "$BASE/api/orgs/invitations/accept" \
  -H 'Content-Type: application/json' \
  -d '{"token":"'"$TOKEN"'","name":"Invitee","password":"correct-horse-battery-staple"}'
curl -sS -D- -X DELETE "$BASE/api/orgs/$ORG/invitations/$INV" \
  -H "Authorization: Bearer $ADMIN"
```

**Expected.** A manager (org owner or admin) can list and create. Create is 201. `role` is optional and defaults to `member`. Allowed values are `admin` and `member`. `owner` is rejected. The JSON body does not include the accept token. The token is in the queued email (`/console/invitations/accept?token=…`). With `MAIL_MAILER=log`, read it from the log. `POST /api/orgs/invitations/accept` is unauthenticated: body is `token`, plus optional `name` and `password` when that email has no account yet. An existing user with that email is added without a new password. Resend and revoke use the invitation id. The console page `GET /console/invitations/accept` and its POST complete the same flow in the browser. `CHARTER_DISABLE_INVITATIONS=true` removes these routes (404) and leaves `/api/orgs/{id}` mounted.

**Negative.** Accept with a token that does not match a pending invite is 404. An expired, revoked, or already-accepted invite is 400. A Core server returns 404 on `/api/orgs/invitations/accept`.

### AT-PRO-006 Org SSO

**License.** Pro with organizations and SSO. An OIDC issuer you control, or `blocked`.

**Steps.**

```sh
curl -sS -D- -X PUT "$BASE/api/orgs/$ORG/sso" \
  -H "Authorization: Bearer $ADMIN" \
  -H 'Content-Type: application/json' \
  -d '{"issuer":"https://idp.example.test","clientId":"cid","clientSecret":"sec","domains":["example.test"],"enabled":false}'
curl -sS -D- "$BASE/api/orgs/$ORG/sso" -H "Authorization: Bearer $ADMIN"
curl -sS -D- "$BASE/api/orgs/sso/authorize?domain=example.test"
curl -sS -D- -X DELETE "$BASE/api/orgs/$ORG/sso" -H "Authorization: Bearer $ADMIN"
```

**Expected.** PUT requires `issuer`, `clientId`, and `clientSecret`. `domains` is required when `enabled` is true. `enabled` defaults to false. The issuer must be a public host. Charter loads `/.well-known/openid-configuration` and applies the same address guard as webhooks. GET returns the settings. DELETE removes them. Authorize accepts `domain=` or `org_id=`. Optional `callbackURL` is a same-site relative path or an allowed origin. The callback is `GET /api/orgs/sso/callback`. A verified IdP email whose domain is listed creates or links the user, adds org membership when needed, and sets the session cookie. Charter refuses to link the login to an operator account. `CHARTER_DISABLE_SSO=true` removes this set and leaves organizations mounted. Organizations disabled removes SSO even when the SSO toggle is left on.

**Negative.** A Google OAuth state must fail `GET /api/orgs/sso/callback`. An org SSO state must fail `GET /api/auth/oauth/google/callback`. Social login stays on AT-HTTP-AUTH-012.

### AT-PRO-007 Console organization pages

**License.** Pro with organizations.

**Steps.** `GET` and `POST /console/access/organizations` and `GET` and `POST /console/access/organizations/{org_id}` as an operator and as a reader.

**Expected.** Operator can create and open an organization. A reader does not get the management controls. The data matches `charter org ls`.

**Negative.** On Core, `/console` is already 404 (AT-PRO-001). Mark this case `blocked` there and run it only on Pro.

### AT-PRO-008 License CLI gates the switches

**License.** A valid token and a second run with the file removed.

**Steps.** `charter license set` with the token. Restart `serve`. Hit `/console` and `/api/orgs/`. Remove the license file, unset `CHARTER_LICENSE_KEY`, restart, and hit the same paths.

**Expected.** With the key, the surfaces in the token's feature list are mounted unless a disable flag is set. Without the key, they 404 and `/healthz` stays 200.

**Negative.** `license set` of garbage does not enable `/console`.

## Webhooks and background work

Delivery is outbound HTTP only. Charter does not mount an inbound webhook receiver. Lifecycle names: `{resource}.created`, `{resource}.updated`, `{resource}.replaced`, `{resource}.deleted`. Patterns: exact name, `posts.*`, `*.created`, `*`.

Payload:

```json
{
  "event": "posts.created",
  "resource": "posts",
  "id": "<uuid>",
  "before": null,
  "after": {"title": "Hello"},
  "actor": {"userId": "<uuid>", "role": "user"},
  "trace": {"traceId": "…", "spanId": "…", "traceparent": "…"}
}
```

Creates set `before` to null. Deletes set `after` to null. `fieldIds` in config are field names, not registry UUIDs. A non-empty list keeps `id` plus those keys. Headers: `x-charter-event`, and `X-Charter-Signature: sha256=<hex>` (HMAC of the body) when the row has a secret. Import generates that secret. Do not put a secret in the TOML file. Optional `traceparent` when a trace was captured.

Queue name: `webhooks`. Job type in the queue table: `webhooks.deliver`. Non-2xx and transport errors retry until the attempt budget. Default budget when the row has no retry config is 5. Cap is 20. A deleted or disabled webhook is dropped, not retried.

### AT-WORK-001 Pattern match enqueues one job per subscription

**Preconditions.** Worker may be stopped so you can read `metadata_queue_jobs` before delivery. Two webhooks: `posts.created` and `posts.*`. One webhook: `favorites.*`.

**Steps.** POST `/v1/posts` as a user who can create. Inspect the queue.

**Expected.** Jobs exist for the two posts subscriptions and not for `favorites.*`. Each job carries the webhook id and the event name. The URL is read from the row at delivery time, so a PATCH of the URL applies to jobs already queued.

**Negative.** A disabled webhook gets no job, or the job returns success without an HTTP call. Record which one you observed. Both satisfy "no delivery".

### AT-WORK-002 Delivery HMAC and retry

**Preconditions.** `CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS=true` only if the target is loopback. Otherwise use a public HTTPS URL you control. Worker running.

**Steps.** Point a webhook at your listener. Create a post. Answer 500 once, then 200.

**Expected.** The first request includes `x-charter-event: posts.created` and `X-Charter-Signature: sha256=<hex>` over the raw body. A 500 causes another attempt. A 200 completes the job. A loopback URL with the allow-flag unset never connects.

**Negative.** A signature computed over a re-serialized body you pretty-printed will not match. Hash the exact bytes.

### AT-WORK-003 Import batch jobs

**Preconditions.** `charter serve --no-worker` in one terminal, `charter work --queue imports` in another. CSV from AT-HTTP-V1-009.

**Steps.** POST `?action=import`. Watch the worker log. GET the resource.

**Expected.** The HTTP call returns 202 before the rows are visible. The worker inserts them. A second worker on `imports` does not double-insert the same batch.

**Negative.** With no worker at all, the 202 still returns and the rows stay absent. That is a pass for the HTTP contract and a blocked delivery, not a failed 202.

### AT-WORK-004 Mail queue

**License.** Pro invitations, or any other mail the build sends.

**Preconditions.** `MAIL_MAILER=log`. Worker running (embedded or `charter work`, queues include `mail`).

**Steps.** Create an invitation (AT-PRO-005). Read the server log.

**Expected.** A mail job runs and the log mailer prints the message, including the accept link. `MAIL_MAILER=smtp` with a bad host records a failed job and retries.

**Negative.** Production plus invitations plus `MAIL_MAILER` left at `log` does not reach this case. The process refuses to start.

### AT-WORK-005 Embedded worker versus `--no-worker`

**Preconditions.** Two runs.

**Steps.** Create a webhook delivery under default `serve`, then under `serve --no-worker` without a `charter work` process.

**Expected.** The default run delivers. The `--no-worker` run leaves the job queued until you start `charter work`. `charter dev` and `charter mcp` also start a worker in-process.

**Negative.** `--worker-concurrency 1` still delivers. It only limits parallelism.

### AT-WORK-006 Ledger rows for operator writes

**Preconditions.** Operator. AT-HTTP-REG-006.

**Steps.** Create a resource over `/registry` or the CLI. `GET /registry/ledger?subject_id=` if you have the id, or list and find the new row.

**Expected.** An audit row exists for the mutation. GET by id returns it. The data plane's record create also shows up when the ledger is wired to that path. Record the `action` string you saw rather than requiring a specific verb beyond what the row contains.

**Negative.** POST `/registry/ledger` does not append.

## Cross-cutting

### AT-X-001 Public bind, signing key, and HSTS

**Preconditions.** Cookbook startup policy. A host header you can inspect (`curl -D-`).

**Steps.**

```sh
"$CHARTER" serve --host 0.0.0.0
COOKIE_SIGNING_KEY="$(openssl rand -base64 64)" "$CHARTER" serve --host 0.0.0.0
APP_ENV=development COOKIE_SIGNING_KEY="$(openssl rand -base64 64)" \
  "$CHARTER" serve --host 0.0.0.0
"$CHARTER" dev --host 127.0.0.1
"$CHARTER" dev --host 0.0.0.0
```

**Expected.** `serve` on a public bind without a signing key refuses to start, including when `APP_ENV` is `test` or unset. With a key of at least 64 bytes, it starts, and responses include an HSTS header. HSTS is set for a public bind even when `APP_ENV=development`. `dev` on loopback starts without a signing key. `dev` on `0.0.0.0` without a signing key refuses (`config.invalid_env`).

**Negative.** A short key fails startup on loopback as well.

### AT-X-002 Panic becomes 500 and the process stays up

**Preconditions.** Only if you have a debug hook that panics. Otherwise mark `blocked`. The cookbook case is `a_panicking_handler_returns_500_and_the_server_keeps_serving`.

**Steps.** Trigger the panic once. Then `GET /healthz`.

**Expected.** The panicked request is 500. `/healthz` is still 200. The process did not exit.

**Negative.** Do not add a panic route to the product to satisfy this case.

### AT-X-003 Content types

**Preconditions.** A create call and an error call.

**Steps.** Send create with `Content-Type: application/json` and with `application/vnd.api+json`. Send a registry POST as `application/json`.

**Expected.** `/v1` accepts `application/vnd.api+json`. Record whether bare `application/json` is also accepted. Do not require it. Registry POST accepts flat JSON. Error responses on `/v1` use `application/vnd.api+json`. SSE uses `text/event-stream`. OpenAPI YAML uses `text/yaml`.

**Negative.** A `/v1` success with `text/html` is a failure.

### AT-X-004 CORS reflects only a trusted origin

**Preconditions.** `CHARTER_BASE_URL=http://127.0.0.1:3000`. Optional `CHARTER_TRUSTED_ORIGINS=https://app.example.test`.

**Steps.**

```sh
curl -sS -D- -X OPTIONS "$BASE/v1/posts" \
  -H 'Origin: http://127.0.0.1:3000' \
  -H 'Access-Control-Request-Method: GET'
curl -sS -D- -X OPTIONS "$BASE/v1/posts" \
  -H 'Origin: https://evil.example' \
  -H 'Access-Control-Request-Method: GET'
```

**Expected.** The trusted origin, including the base URL, is reflected in `Access-Control-Allow-Origin`. `https://evil.example` is not reflected.

**Negative.** `*` as the reflected origin is a failure unless you have configured every origin on purpose. The default trusted set is the base URL plus `CHARTER_TRUSTED_ORIGINS`.

### AT-X-005 Concurrent sign-in does not fork the user

**Preconditions.** OAuth mock for the cookbook race, or two parallel password sign-ups of the same email.

**Steps.** Fire two identical OAuth callbacks, or two sign-ups, at the same time.

**Expected.** One user row. One of the requests returns the conflict or the single session. You do not get two users with the same email.

**Negative.** Two rows with the same email is a failure.

### AT-X-006 Docs and live writes agree on relations

**Preconditions.** A relation field. Docs enabled. This is the QA checklist's "every run" item.

**Steps.** Read the docs example for create on that resource. Send that JSON to `POST /v1/{resource}`. GET with `?include=` as the fetch example shows.

**Expected.** The write example has relation ids in `attributes` and no `relationships`. The live 201 matches that shape. The live include response stays inside the related resource's read scope.

**Negative.** A docs example that tells the client to send `relationships` on POST is a docs bug. File it against the generated page.

### AT-X-007 OpenTelemetry smoke

**Preconditions.** `OTEL_EXPORTER_OTLP_ENDPOINT` pointed at a collector. `charter setup`'s `compose.yaml` includes an `lgtm` service on OTLP gRPC port 4317 when you use that stack. Prometheus on that stack listens on host port `9090`.

**Steps.** Set the endpoint. Restart. `GET /healthz` and `GET /v1/posts`. Wait about ten seconds for the metrics export interval.

**Expected.** The process starts even if the collector is down (warning, then stderr logs). With the collector up, a span arrives with `service.name` and `service.version` set by Charter. `db.query.text` is present only when `CHARTER_OTEL_CAPTURE_SQL=true`. Metrics arrive for `charter.http.requests`, `charter.http.request.duration`, `charter.db.queries`, and `charter.db.query.duration`. On the `lgtm` Prometheus API those appear as `charter_http_requests_total`, `charter_http_request_duration_{bucket,sum,count}`, `charter_db_queries_total`, and `charter_db_query_duration_{bucket,sum,count}` (no `_milliseconds_` suffix).

**Negative.** `OTEL_SERVICE_NAME` does not override `service.name`.

### AT-X-008 CLI and HTTP registry agree

**Preconditions.** Empty scratch database.

**Steps.** Create a resource, field, attach, and permission with the CLI. Read them back with `GET /registry/...` as an operator. Then create a second resource with POST `/registry/resources` and read it with `charter resources view`.

**Expected.** Names, types, required, sortable, searchable, unique, and permission fields match. `charter export` of that database re-imports cleanly with `--apply` on a second database.

**Negative.** A 60 second delay on CLI enable/disable against a long-running server is expected. A permanent miss is not.

### AT-X-009 Health of a migrated database

**Preconditions.** AT-CLI-MIGRATE-001 and AT-CLI-HEALTH-001.

**Steps.** `charter migrate`, then `charter health --migrations`, twice.

**Expected.** The second migrate is a no-op success. `health --migrations` reports the schema current. It exits 0.

**Negative.** `health --migrations` against an empty database reports pending migrations and still exits 0. A half-applied migration exits non-zero.

### AT-X-010 Credential demotion is immediate

**Preconditions.** Live `crt_` key and a PASETO minted from it.

**Steps.** Revoke the key. Call `/v1` with the PASETO. Separately, disable the user and call with a different still-listed key.

**Expected.** The PASETO from the revoked key is 401. The disabled user's key is 401. A second user is unaffected.

**Negative.** A 200 after revoke is a failure.

## Intentional gaps

These are out of this document on purpose.

- SQLite URLs. The product path is Postgres. The old `sqlite_smoke` scenarios were removed with SQLite support.
- Automating this file into `cargo test` or CI.
- In-process Tower, migration-adoption, queue-transaction rollback, and "every error code is documented" audits from the cookbook's Non-HTTP section. Use them as developer tests, not as this pass.
- Marketing site (`www/`; legacy Topcoat under `sites/charterapp.dev`). They are not the API binary. `/` on the API is not the marketing homepage.
- An inbound webhook URL. Delivery is outbound only.
- Admin MCP `update_webhook`. Update is CLI and `PATCH /registry/webhooks/{id}`.
- Granting the `import` action from `charter permissions create` or `POST /registry/permissions`. Use `import config`.
- `dump-cli`. Hidden maintainer command.
- License signer (`CHARTER_LICENSE_SIGNING_KEY`, `CHARTER_LICENSE_API_URL`, `CHARTER_LICENSE_SIGNING_KID`). Customer acceptance uses `CHARTER_LICENSE_KEY`, `CHARTER_LICENSE_PATH`, `CHARTER_LICENSE_TRUSTED_KEYS`, `CHARTER_LICENSE_URL`, and `CHARTER_LICENSE_API_KEY`.
- Replaying SSE from `Last-Event-ID`. Reconnect starts a new snapshot.
- The exact HTML of `/console/monitor/logs` when the page has no log source. Record what you see.
- A full OAuth or OIDC login against Google, GitHub, or a private issuer without test credentials. Mark those cases `blocked`.
