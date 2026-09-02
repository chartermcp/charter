# Environment variable reference

Every setting Charter reads from the environment, where it reads it, and what happens when it is
missing or wrong. Nothing here is required except `DATABASE_URL`.

`charter` loads an env file before it parses arguments, then reads `std::env` as usual. A variable
already set in the real environment wins over the same key in the file, so exporting in your shell
overrides `.env` without editing it.

The file is the first of these that exists: `--env-file <path>`, then `CHARTER_ENV_FILE`, then
`./.env`. An explicit path that cannot be read is `config.env_file_unreadable`, while an absent
`./.env` is not an error.

Lines are `KEY=VALUE`, with `#` comments, an optional `export ` prefix, and optional surrounding
quotes. A line without `=` is `config.env_file_malformed`, reported as `path:line`, and that
applies to the implicit `./.env` too. `KEY=` leaves the variable *unset* rather than setting it to
the empty string, so a placeholder line in a template does not turn into a parse failure.

`.env.example` in the repo root lists most of these with their defaults commented out.

## How values are parsed

Parsing is not uniform, and the difference matters when a value is rejected.

| Shape | Accepts | Anything else |
| --- | --- | --- |
| Flag-backed boolean | `1`/`true`/`on`/`yes`, `0`/`false`/`off`/`no`, empty, any case, trimmed | Under `charter serve` or `mcp`, a usage error, exit 2. An embedded server reading the variable directly gets false. |
| Literal boolean | The exact string `true` or `false`. Each row says which of the two does the work. | Treated as the default |
| Flag-backed number | A whole number | Usage error, exit 2 |
| `serve`-only number | A whole number, whitespace trimmed | `config.invalid_env`, exit 5, naming the variable and the value |
| Duration in seconds | A whole number of seconds | Silently falls back to the default |
| List | Comma-separated, entries trimmed, blanks dropped | Depends on the row |

The flag-backed rows are clap `env = ...` fallbacks. The command-line flag wins, and the variable
only applies when the flag is absent. Each row lists its flag so the two stay connected.

## Database

Read by every subcommand that touches Postgres.

| Variable | Default | Controls |
| --- | --- | --- |
| `DATABASE_URL` | none, **required** | Postgres connection URL, e.g. `postgres://user:pass@host:5432/db`. It has no flag, because a URL carries credentials and those should not land in shell history or `ps`. Unset is `config.missing_env`, exit 5. |
| `DATABASE_MAX_CONNECTIONS` | `10` | Pool size. `charter serve` only. |
| `CHARTER_STATEMENT_TIMEOUT_MS` | unset | Postgres `statement_timeout` applied to pooled connections. `charter serve` only. |

## Server

| Variable | Flag | Default | Controls |
| --- | --- | --- | --- |
| `CHARTER_HOST` | `--host` | `0.0.0.0` under `serve`, `127.0.0.1` under `dev` | Bind address. `dev` binds loopback only, so a development server is not reachable from the network. |
| `CHARTER_PORT` | `-p`/`--port` | `3000` | Listen port. |
| `CHARTER_HTTP_WORKERS` | — | available cores | HTTP worker threads. `charter serve` only. |
| `CHARTER_API_NAME` | — | `Charter API` | Display name in the docs header. |
| `CHARTER_BASE_URL` | — | `http://localhost:8000` | Public base URL. It builds the OAuth `redirect_uri`, sets the default post-login redirect, and counts as a trusted origin without appearing in `CHARTER_TRUSTED_ORIGINS`. Charter does not validate it as a URL. |

## Feature toggles

Each of these unmounts part of the HTTP surface. Charter reads them twice, once as the fallback
behind the matching `serve` flag and again inside the crate that owns the routes. Either path is
enough to turn the feature off, so a library embedding `Server` still honours the variable even
though it never sees the flag.

| Variable | Flag | Default | Unmounts |
| --- | --- | --- | --- |
| `CHARTER_DISABLE_DOCS` | `--no-docs` | `false` | `/docs` and its assets |
| `CHARTER_DISABLE_OPENAPI` | `--no-openapi` | `false` | `/openapi.json` and `/openapi.yaml` |
| `CHARTER_DISABLE_METADATA` | `--no-metadata` | `false` | the `/v1/metadata` control plane |
| `CHARTER_DISABLE_MCP_SERVER` | `--no-mcp` | `false` | `/mcp` |
| `CHARTER_DISABLE_SCHEMA_INIT` | `--no-schema-init` | `false` | the startup `CREATE TABLE IF NOT EXISTS` pass. Assumes an already-migrated database. Applies to `serve` and `mcp`. |

## Control plane (OIDC)

These validate bearer tokens for `/v1/metadata` and `/api/admin`. The whole plane defaults to
refusing. With `OIDC_ISSUER_URL` unset, Charter rejects every control-plane request rather than
letting it through.

| Variable | Default | Controls |
| --- | --- | --- |
| `OIDC_ISSUER_URL` | unset | Expected `iss` claim, and the switch for the control plane as a whole. Empty counts as unset. |
| `OIDC_AUDIENCE` | falls back to `OIDC_CLIENT_ID` | Expected `aud` claim. If the issuer is set and neither of these is, Charter logs an error and disables the control plane rather than skipping the audience check. |
| `OIDC_CLIENT_ID` | unset | Audience fallback only. No client secret is used. |
| `OIDC_JWKS_REFRESH_INTERVAL_SECS` | `900` | How long a fetched JWKS is served before a refresh. |
| `OIDC_JWKS_FORCED_REFRESH_COOLDOWN_SECS` | `10` | Minimum gap between refreshes forced by an unknown `kid`. |
| `OIDC_MAX_TOKEN_LIFETIME_SECS` | `3600` | Longest token lifetime accepted, whatever the issuer's `exp` says. |

`crates/oidc` reads nothing itself. `crates/server/src/services/admin/config.rs` reads these and
passes them in.

## Deployment environment and sessions

| Variable | Default | Controls |
| --- | --- | --- |
| `APP_ENV` | unset, meaning not production | Only the exact strings `production` and `prod` count, case-sensitively. Production turns on `Secure` cookies, makes `COOKIE_SIGNING_KEY` mandatory, and makes `charter dev` and `admin create --password` refuse to run (`runtime.production_refused`, exit 6). |
| `COOKIE_SIGNING_KEY` | a fixed dev key | HMAC key for session cookies. Must be at least 64 bytes, in production or out. Unset in production, or too short anywhere, fails `AppState` construction, so the server does not start. |
| `SESSION_TTL_SECONDS` | `604800` (7 days) | Session row lifetime. |
| `CHARTER_DEFAULT_ROLE` | `user` | Role given to a new user when none is specified. |
| `CHARTER_TRUSTED_ORIGINS` | empty | Extra origins accepted as an OAuth `callbackURL`, on top of `CHARTER_BASE_URL`. Comma-separated, not validated per entry. |
| `CHARTER_TRUSTED_PROXIES` | empty | Peer IPs whose `X-Forwarded-For`/`X-Real-Ip` Charter honours when identifying a client for rate limiting. Comma-separated IP addresses. Charter logs a warning and drops any entry that does not parse, leaving the rest in force. |

## Email and password auth

The booleans here are all literal-boolean rows, and they do not key off the same literal. Some
respond only to `true`, others only to `false`. A value Charter does not recognise falls back to
the default silently, so it is worth getting exact.

| Variable | Default | Controls |
| --- | --- | --- |
| `ENABLE_EMAIL_PASSWORD_LOGIN` | `true` | Only the exact string `false` disables `/sign-up/email` and `/sign-in/email`. |
| `ENABLE_PASSWORD_SIGNUP` | `true` | Only the exact string `false` disables it, which makes the instance invite-only while leaving sign-in working. |
| `REQUIRE_EMAIL_VERIFICATION` | `false` | Only the exact string `true` makes `/sign-in/email` reject unverified accounts. |
| `PASSWORD_MIN_LENGTH` | `12` | Minimum length, counted in Unicode scalar values rather than bytes. An unparseable value falls back to the default without complaint. |
| `PASSWORD_REQUIRE_UPPERCASE` | `false` | Only the exact string `true` enables it. |
| `PASSWORD_REQUIRE_LOWERCASE` | `false` | Only the exact string `true` enables it. |
| `PASSWORD_REQUIRE_NUMBER` | `false` | Only the exact string `true` enables it. |
| `PASSWORD_REQUIRE_SPECIAL` | `false` | Only the exact string `true` enables it. Non-alphanumeric and non-whitespace. |

A policy violation surfaces as a `registry.invalid`-style validation error naming the rule
(`min_length`, `password_uppercase`, and so on), not as a config error.

## Social login

Google and GitHub, configured by prefix. A provider is enabled only when both its client id and
client secret are set. Either half missing leaves it off, with no warning.

| Variable | Default | Controls |
| --- | --- | --- |
| `AUTH_GOOGLE_CLIENT_ID`, `AUTH_GOOGLE_CLIENT_SECRET` | unset | Enables and configures Google login. |
| `AUTH_GITHUB_CLIENT_ID`, `AUTH_GITHUB_CLIENT_SECRET` | unset | Enables and configures GitHub login. |
| `AUTH_{GOOGLE,GITHUB}_AUTH_URL` | the provider's published URL | Overrides the authorization endpoint. |
| `AUTH_{GOOGLE,GITHUB}_TOKEN_URL` | the provider's published URL | Overrides the token endpoint. |
| `AUTH_{GOOGLE,GITHUB}_USERINFO_URL` | the provider's published URL | Overrides the userinfo endpoint. |

The three URL overrides exist for staging identity providers and test mocks. Scopes are fixed.

## Webhooks

| Variable | Default | Controls |
| --- | --- | --- |
| `CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS` | `false` | Lets webhook delivery reach loopback, private and link-local addresses. Off means the request-forgery guard rejects them. Turn it on only against a target you control, such as a mock server in a test. |

## Background worker

`charter serve` runs a worker in-process unless told not to. `charter work` runs one on its own.

| Variable | Flag | Default | Controls |
| --- | --- | --- | --- |
| `CHARTER_DISABLE_WORKER` | `--no-worker` | `false` | Stops `serve` from running a worker in-process. |
| `CHARTER_WORKER_CONCURRENCY` | `--worker-concurrency` | `4` | Concurrent jobs for the worker inside `serve`. |
| `CHARTER_WORK_QUEUES` | `--queue` | every queue a first-party job uses | Which queues `charter work` drains. Comma-separated, because a variable cannot repeat a flag. |
| `CHARTER_WORK_CONCURRENCY` | `-c`/`--concurrency` | `4` | Concurrent jobs for `charter work`. |
| `CHARTER_WORK_VISIBILITY_TIMEOUT` | `--visibility-timeout` | `300` | Seconds a claimed job stays invisible before it is retried. |

## MCP

| Variable | Default | Controls |
| --- | --- | --- |
| `CHARTER_MCP_ROLE` | unset | The role `get_record` and `list_records` act as when checking permissions. It has no default, so with it unset those two tools refuse rather than read unscoped, and an operator has to name the role they mean. Blank counts as unset. |
| `CHARTER_MCP_STRICT` | `false` | Narrows the server to protocol `2026-07-28` and rejects older clients. |

## Telemetry

| Variable | Default | Controls |
| --- | --- | --- |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | unset | The switch for OTLP export. When it is set and non-empty, Charter exports traces, metrics and logs there. Otherwise telemetry is a no-op and plain stderr logging installs instead. A broken setup warns and falls back rather than failing startup. |
| `RUST_LOG` | `info` | `tracing-subscriber` filter directives, e.g. `info,charter_server=debug`. Overrides the verbosity `-v` computes. A value that does not parse is discarded silently. |
| `CHARTER_OTEL_CAPTURE_SQL` | `false` | Records `db.query.text` on database spans. Off by default because query text can carry literal values from the row. |

The OTLP exporters do not set a timeout, compression, headers or protocol explicitly, so the
`opentelemetry-otlp` SDK's own `OTEL_EXPORTER_OTLP_TIMEOUT`, `_COMPRESSION`, `_HEADERS` and
`_PROTOCOL` still apply, along with their per-signal `_TRACES_`/`_METRICS_`/`_LOGS_` forms. The
dependency handles those, not Charter. `OTEL_RESOURCE_ATTRIBUTES` works the same way, except that
Charter sets `service.name` and `service.version` explicitly afterwards and those win on merge.
That also means `OTEL_SERVICE_NAME` has no effect, despite being an OTel convention.

## CLI

| Variable | Flag | Default | Controls |
| --- | --- | --- | --- |
| `CHARTER_ENV_FILE` | `--env-file` | `./.env` | Which env file to load. Charter reads it from the real environment only, since it resolves the path before parsing any file. Setting it *inside* an env file does nothing. |
| `CHARTER_VERBOSE` | `-v`/`--verbose` | `0` | Log verbosity, `0`–`255`. The flag counts repetitions, while the variable is an absolute level. |
| `CHARTER_CONFIG_PATH` | `--path` on `import config` | none | Config file to import. Because clap treats an env-supplied value as satisfying a required argument, setting this lets `charter import config` run with no flags at all. |
| `CHARTER_EXPORT_PATH` | `--path` on `export` | none, required | Where `charter export` writes. |
| `CHARTER_EXPORT_FORMAT` | `--format` on `export` | `toml` | `yaml` or `toml`. |

`charter setup` also reads `PATH`, and `PATHEXT` on Windows, to work out whether the `claude`,
`codex` and `gemini` CLIs are installed, so it can tailor its registration hints. Neither is
configuration. An absent `PATH` just means it reports nothing found.

## Not read by Charter

These appear in the repo but other software consumes them. They are listed so a search that lands
on one does not send you looking for a Rust read site.

| Variable | Where | Consumed by |
| --- | --- | --- |
| `POSTGRES_USER`, `POSTGRES_PASSWORD`, `POSTGRES_DB` | `compose.yaml`, `.devcontainer/compose.yaml` | the `postgres` image |
| `KC_BOOTSTRAP_ADMIN_USERNAME`, `KC_BOOTSTRAP_ADMIN_PASSWORD`, `KC_HEALTH_ENABLED` | `compose.yaml` | the Keycloak image, under the `keycloak` profile |
| `GF_PATHS_DATA` | `compose.yaml` | the `grafana/otel-lgtm` image |
| `CHARTER_IMAGE` | `justfile` | `just`, naming the local Docker image. Shares the prefix but is not read by the binary. |
| `TARGETARCH` | `Dockerfile` | Docker buildx, filled in per platform |
| `CARGO_HOME`, `RUSTUP_HOME` | `.devcontainer/devcontainer.json` | the Rust toolchain |
| `CARGO_TERM_COLOR`, `CARGO_INCREMENTAL`, `CARGO_NET_RETRY`, `CARGO_TARGET_DIR`, `RUSTUP_MAX_RETRIES` | CI workflows | `cargo` and `rustup` |

A handful of names that look like variables are Rust constants: `SESSION_COOKIE_NAME`,
`ADMIN_AUDIENCE`, `MAX_IMPORT_ROWS`, `MAX_LIMIT`, `ALLOWED_ALGORITHMS`, `JSONAPI_CONTENT_TYPE`,
`STANDARD_COLUMNS` and others. They are compiled in, and the environment cannot change them.
`CARGO_PKG_VERSION` and `CARGO_MANIFEST_DIR` are `env!` macros that Cargo resolves at build time.
