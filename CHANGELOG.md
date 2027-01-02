# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Before 1.0.0 there is no compatibility promise between releases.

## [Unreleased]

### Changed

- Homebrew installs Charter as a formula. Run `brew install chartermcp/charter/charter`. If you already installed the old cask, run `brew uninstall --cask charter` first.
- The Release workflow asks for `release` environment approval as soon as the tag check passes, so a reviewer can approve while the binaries build.
- Release binary jobs cache Cargo artifacts per target.
- The Linux arm64 release binary builds on an ARM runner.

## [1.0.0-rc.2] - 2026-12-31

Still a public release candidate. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- `charter version` prints the Charter version and checks GitHub Releases for a newer one. If that check fails, the command still prints the local version.
- Added usage metrics for every Assistant run in the console and the terminal. Each run records its provider, model, outcome, model and tool calls, tokens, text lengths, and timing. Charter stores these metrics in the database and exports them on `assistant.run` and `assistant.tool` spans. The metrics leave out prompts, answers, and tool data.
- The console has an Assistant metrics page at `/console/assistant/metrics`. It shows run counts, outcomes, tokens, and timings for console and terminal questions, including conversations that were deleted. The metrics still leave out prompts, answers, and tool data.
- `charter serve` starts a queue worker for webhook deliveries unless `QUEUE_CONNECTION` is `sync` or `discard`. The worker restarts if it exits. Serve stops it when the server shuts down.
- Serve and the scheduler prune finished webhook deliveries, expired or revoked tokens, and failed jobs older than `CHARTER_PRUNE_AFTER_DAYS` (default 30). Set the variable to `0` to keep them.
- The console tokens page paginates results and adds search plus Active, Revoked, and All tabs.

### Changed

- The published container image now has GHCR labels for the source repository, description, and license. Multi-arch indexes have the same labels, so the package page can show them.
- When `CACHE_STORE` is unset, Charter uses the database cache so a token revoked in the CLI stops working in `serve`.
- `.env.example` sets `QUEUE_CONNECTION=database`. `charter serve` runs the worker that delivers those jobs.
- `record.updated` ledger and webhook payloads include both `attributes` and a `changes` map of `{old, new}` values. Sensitive fields and secret-looking names stay `[redacted]` in both.
- Password changes and session token issue are rate limited to 10 requests per minute. `/v1` and `/mcp` answer a missing or invalid token with `401` and `WWW-Authenticate: Bearer`.
- Changing your own email clears `email_verified_at`. Social login that claims an unverified account replaces an earlier provider link and ends that account's tokens and sessions.
- The console shows Retry only on failed webhook deliveries.

### Fixed

- Fixed `charter --version` on a fresh install. It now prints the Charter version without connecting to Postgres.
- Record writes and their ledger entries commit together. A failed ledger insert rolls the record back.
- Webhook delivery no longer follows redirects, and IPv4-mapped IPv6 destinations follow the same private-address rules as IPv4.
- Ledger redaction treats `api_key` as a secret. Names such as `max_tokens` and `token_count` stay visible.
- A webhook created from the CLI is visible to `serve` immediately. The process no longer keeps a stale in-memory list.
- Sensitive field rewrites run in the same transaction as the flag change and update only that key.

### Removed

- Removed the `inspire` console command.

## [1.0.0-rc.1] - 2026-12-28

First public release candidate. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Removed

- Removed the Intel Mac release binary. On macOS, releases, the install script, and the Homebrew cask now support only Apple silicon.

### Fixed

- Fixed the Homebrew publish job so `gh` can download the release archives without a checkout.

## [1.0.0-beta.7] - 2026-12-27

First public beta of this rewrite. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added the operator console at `/console` for users with `CHARTER_ADMIN_ROLE`. Other signed-in users go to `/account`. `CHARTER_DISABLE_CONSOLE=true` hides the console.
- Added Assistant, a read-only chat at `/console/assistant` that answers questions about resources and records. Its tools follow the signed-in user's permissions. Saved conversations keep each run's reasoning, tool calls, and results. You can stop a run and continue later.
- Added provider keys for Assistant. Anyone with console access can save personal keys and manage the system keys everyone shares. `CHARTER_AI_KEY_OVERRIDE=true` ignores saved keys and uses the ones in the environment. `CHARTER_AI_DISABLED_PROVIDERS` lists providers to leave out. Assistant offers Ollama once you save an Ollama key or set `OLLAMA_URL`, `OLLAMA_API_KEY`, or `AI_PROVIDER=ollama`.
- Added a switch in Assistant's settings that turns it off for everyone. `CHARTER_DISABLE_AI=true` does the same from the environment.
- Added `charter assistant`, the same chat in the terminal. It uses system keys or keys from the environment, and reads the records that `CHARTER_ADMIN_ROLE` can read. Its conversations are separate from the console's. Ctrl-C stops a run, and `/steps` shows what the last run did. It still works when `CHARTER_DISABLE_CONSOLE=true`.
- Added Try it on `/docs`. Log in from the docs to store a token for those requests. Relation fields have a picker, which uses `GET /v1/auth_users` for signed-up accounts.
- Added `sensitive = true` on field definitions. Charter encrypts stored values with `APP_KEY` inside the existing `data` JSON, and `APP_PREVIOUS_KEYS` can still decrypt them. By default, REST, MCP, console, and Assistant reads return `"••••••••"` when a value is stored, or `null` when it is empty. To reveal a value, you need read permission on the field and `CHARTER_REVEAL_SECRETS=true`. You also have to ask for it with `?reveal=true`, `?reveal_sensitive=true`, `X-Reveal-Secrets: true`, MCP `reveal: true`, or console `?reveal=true`. Charter ignores reveal requests when that variable is false or unset, and Assistant never reveals. Sensitive fields can't be unique, searchable, or sortable. Charter refuses client filters and sorts on them, though `is_null` and `is_not_null` filters still work. Permission filters and checks can't use them either. Relation fields can't be sensitive. `generatedFrom` can't fill a sensitive field or use one as a source. Charter refuses writes of `"••••••••"`. A `PATCH` that omits the field leaves the ciphertext unchanged. The ledger redacts sensitive fields.
- Added `/login`, `/register`, and `/account`. Signed-in users can change their name, email, and password, and create or revoke their own access tokens.
- Added Microsoft sign-in next to Google and GitHub when `CHARTER_AUTH_MODE=sso`.
- Added built-in `auth_users` as a relation target for signed-up accounts. The name is reserved, so you can't create a resource with it. Config export keeps relations that point at `auth_users`.
- Added `refTable` on permission `in` and `nin` filters so a role can match membership in a related table. `claimField` names the field in that table that must match the caller's claim.
- Added `_or` groups inside one permission's `filters`.
- Added `charter new`. It asks before it writes `compose.yaml`, runs `git init`, copies `.env.example` to `.env`, and starts Postgres. Pass a path to set up another directory.
- Added `charter key:generate`. It writes `APP_KEY` into `.env`. `--show` prints a key without changing the file. `--force` replaces an existing key.
- Added `charter mcp:stdio` for local registry tools. `charter mcp:instructions` prints the commands that register that server with common MCP clients.
- Added `charter license:status`. It prints the host class, cached license result, and last check time.
- Added Markdown versions of the `/docs` pages. `CHARTER_DISABLE_DOCS=true` hides runtime `/docs`.
- Added a Release workflow. Publishing a GitHub Release, including from the GitHub UI, starts it. Drafts don't. The workflow builds Linux and macOS binaries, publishes `ghcr.io/chartermcp/charter`, attaches the tarballs and `SHA256SUMS` to that release, and updates the Homebrew cask. It also attests the release artifacts and signs `SHA256SUMS`.

### Changed

- Charter is now a Laravel for Rust application. Management commands use names such as `resources:list`, `fields:create`, `config:import`, `config:export`, `tokens:create`, and `ledger:list`. Both `charter` with no command and `charter serve` listen on `127.0.0.1:8000`. The health check is `GET /up`. Charter runs pending migrations on boot unless `CHARTER_AUTO_MIGRATE=false`.
- HTTP MCP is at `/mcp` and requires `Authorization: Bearer <token>`. Holders of `CHARTER_ADMIN_ROLE` (default `admin`) get the registry tools. Other tokens get record tools for the resources their roles can use. `charter mcp:stdio` offers only registry tools.
- API auth uses access tokens. Issue one with `charter tokens:create`, `POST /api/auth/token`, or, after a web login, `POST /api/auth/token/session`. Revoke one with `charter tokens:revoke` or `DELETE /api/auth/token`. Tokens expire after `CHARTER_TOKEN_TTL` seconds (default 30 days).
- Sign-up is off by default. Set `CHARTER_ALLOW_SIGNUP=true` to allow `POST /api/users` and `/register`. `CHARTER_DEFAULT_ROLE` names the role new users get. A signed-in caller can `GET` or `PATCH /api/user` and, in password mode, `PUT /api/user/password`.
- `CHARTER_AUTH_MODE` is `password` (default) or `sso`. `sso` mode hides password login and `POST /api/auth/token`.
- `/v1` writes now require `Content-Type: application/vnd.api+json`.
- `/api` writes now accept `application/json` only.
- `GET /v1` now lists the enabled resources the caller can read.
- Charter reads its license from `CHARTER_LICENSE`, an opaque token. `charter new` fills in a blank value. Private hosts skip the remote check. On a public host, Charter asks `CHARTER_LICENSE_VERIFY_URL` (default `https://chartermcp.com/api/licenses/verify`) whether the token is valid for that host. An unlicensed public host still serves REST, MCP, docs, and the console. Operators see a log warning and a console banner.
- `charter serve` can terminate TLS. Set `--tls-cert` or `SERVER_TLS_CERT`, and `--tls-key` or `SERVER_TLS_KEY`. Use a PEM file path or PEM text. If you omit the key, Charter reads it from the cert file. The port then accepts only HTTPS. Set `--tls-client-ca` or `SERVER_TLS_CLIENT_CA` to require a client certificate signed by that CA. Leave TLS unset for plain HTTP, including behind a reverse proxy or load balancer.
- Webhooks now subscribe to system events from the catalog, including `record.*`. The CLI and the console can manage endpoints, deliveries, pings, and retries. MCP can list them. Charter signs with `CHARTER_WEBHOOK_SECRET` unless a webhook sets `secretEnv`. Header values are environment variable names, and export writes only those names. On boot, Charter warns when a referenced environment variable is missing. `charter new` fills in a blank `CHARTER_WEBHOOK_SECRET`.
- Charter generates `/llms.txt` and `/llms-full.txt` from the live registry. `CHARTER_LLMS_TITLE` and `CHARTER_LLMS_SUMMARY` replace the generated heading and summary. `CHARTER_LLMS_PATH` and `CHARTER_LLMS_FULL_PATH` serve your own files instead. `CHARTER_DISABLE_LLMS=true` hides those routes.
- Charter caches `/llms.txt`, `/llms-full.txt`, Markdown docs, and OpenAPI documents for `CHARTER_DOCS_CACHE_TTL` seconds (default 30). Set it to `0` to render those responses on every request. Editing a resource, field, permission, or role clears the cache immediately.
- `charter config:import` still previews changes unless you pass `--apply`. `--prune` also needs `--yes`. After a prune that deletes resources, restart `charter serve` so the routes match.
- Charter refuses `?include=` with "`include` is not supported yet".
- Permission actions are `create`, `read`, `update`, and `delete`.
- Product docs and install links use chartermcp.com.
- The project license is the Snaapi license in `LICENSE.md`.

### Removed

- Removed hashed API keys (`crt_…`) and the `api-keys` commands. Callers now send an access token.
- Removed Resource MCP at `/v1/mcp` and `charter mcp api`. Record tools are now on `/mcp`.
- Removed CSV and Excel import, organizations, invitations, and org SSO.
- Removed Server-Sent Events on `/v1`.
- Removed `charter setup`, `charter dev`, `charter upgrade`, and `charter work`.
- Removed `CHARTER_SETUP_TOKEN` and `/setup`.
- Removed `charter license set`, `charter license refresh`, and `CHARTER_LICENSE_KEY`.
- Removed binding `uniqueWith`.
- Removed the `/healthz` check. Use `GET /up` instead.

### Fixed

- Fixed a bug where updates and deletes ignored the caller's read filters. A row that `GET` hides now returns 404 on `PATCH`, `PUT`, and `DELETE` too.
- Fixed a bug where permission `nin` filters skipped missing and null values. They now match those values, the same way a client `nin` query does.
- Fixed a bug where writes accepted relation ids that do not belong to a live related record.
- Fixed a bug where permission row filters that use `gt`, `gte`, `lt`, or `lte` compared numbers as text. "`views` at most 5000" let through 12000 and hid 900. Records with a missing or non-numeric value don't match. Existing rules need no edits, but some people may see different records after upgrading.
- Fixed a bug where permission row filters that use `eq`, `neq`, `in`, or `nin` treated 5 and 5.0 as different numbers. A "not equal to 5" rule used to let 5.0 through, and an "equals 5" rule hid it.
- Fixed a bug where saving a record overwrote fields the role can write but not read. The console form cleared them or reset them to defaults, and so did `PUT /v1/{resource}/{id}` when the request left them out. The form now sends only the fields you change, and `PUT` keeps omitted fields the caller cannot read. A required field the role cannot read no longer blocks the save.
- Fixed a bug where relation dropdowns and record counts on the console's resource and record pages ignored the signed-in user's read permission. They now leave out records that a row filter hides, and dropdown labels use only fields the user can read. Without read access to the related resource, the dropdown is empty.
- Fixed a bug where editing a `datetime` field in the console shifted it by the browser's UTC offset. The form now shows and saves these fields in UTC.
- Fixed a bug where `timestamp` fields in the console used a date picker. The picker showed them as empty and could not save them. Those fields now have a number input.
- Fixed a bug where `fields=` rejected `id`, `created_at`, and `updated_at`. Records always include those system columns, even when a role's read fields omit them.
- Fixed a bug where HTML routes such as `/docs`, `/login`, and `/console` failed when the `charter` binary started outside a source tree. The binary now contains the views and built frontend assets. It unpacks them when the current directory has no `resources/views`.
- Generated create examples now respect `min_value` combined with `multiple_of`, and use unique email and SKU samples. Markdown create docs mark a field required only when runtime requires it.
- Show docs now list `fields`, `reveal`, and `reveal_sensitive`. Read-only resources omit unused OpenAPI write schemas. `OPTIONS` on a read-only collection advertises only `GET` and `HEAD`.
- Unknown Markdown docs URLs now return a 404 in Markdown. Public `/docs` responses share the cookieless CORS policy of `/llms.txt`.
- `/console/resources` now lists every resource. Relation pickers search the full related set, and they label customers by `full_name`.

### Security

- Charter limits sign-up, login, and token issue to 10 requests per minute. A throttled `/api` or `/v1` call returns a JSON:API `429` with code `too_many_requests`.

## [1.0.0-alpha.6] - 2026-12-01

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `CHARTER_SETUP_TOKEN` on `charter serve`. With that secret, `/setup` creates the first operator and shows an API key once. You can't reuse the secret. When the variable is unset, Charter doesn't serve `/setup`.
- Added `uniqueWith` on bindings. It extends a unique index to sibling JSON keys, for example making `name` unique with `user_id`. Different owners can then use the same label.
- Permission checks accept the `in` operator with a `values` (or `value`) array. On PATCH, they check only the keys the client wrote. A role can allow `parse_status=pending` for retries without resetting that field on every update.
- Added `examples/pocket.toml`, a Pocket-style schema for items and tags. It shows relation filters, per-owner unique tags, URL patterns, and separate write rules for parsers and users.
- Docs pages on charterapp.dev now have a Copy page control for Markdown, the page link, ChatGPT, or Claude. Each article is also available as raw Markdown at `/docs/{slug}.md`.

### Changed

- You can use the system columns `created_at`, `updated_at`, and `id` in `_sort`, filters, and `fields=` without declaring them as resource fields.
- Pattern validation rules accept optional `flags`. For now the only flag is `i`, for case-insensitive matching.
- The homepage now treats `charter.toml` as one option for version control and GitOps, not the only way to change the API.
- The quickstart now starts a local project from one `compose.yaml` that runs Charter and Postgres together. The published port binds to `127.0.0.1`, so the seeded password and API key stay on that machine.
- The OpenTelemetry docs now list the metric names Charter emits (`charter.http.*`, `charter.db.*`, and `csv.import.*`) and their attributes.

### Fixed

- Fixed a bug where filters on many-to-many and one-to-many relation fields matched an empty JSON `data` key instead of junction or child rows. `tags__eq` and `tags__in` now return linked rows.
- Fixed a bug where create skipped a binding's `defaultValue` when that field was outside the role's create allow-list. Charter now sets values such as `parse_status=pending` on insert even when users can't write the field.

## [1.0.0-alpha.5] - 2026-11-14

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `one-to-one`, `one-to-many`, and `many-to-many` relation fields alongside `many-to-one`. You declare the cardinality, and Charter creates the uniqueness constraints, inverse foreign keys, and hidden junction tables.
- Added `GET /.well-known/api-catalog`, a linkset that points clients at `/openapi.json` and `/openapi.yaml`. `HEAD` on that path returns a `Link` header with `rel="api-catalog"`. `/docs` and `/llms.txt` appear in the linkset only when those routes are on. `--no-openapi` removes the catalog with the spec.

### Changed

- Docs headings now include a permalink.

### Fixed

- `?include=` relationship keys now use the relation alias when one is set. A field `kiln_id` with alias `kiln` appears as `relationships.kiln`, as the docs describe. Without an alias, the key is still the field name.
- Resource MCP now reports unique, foreign-key, not-null, and check failures as invalid parameters. The wording matches REST and leaves out the stored value. These failures used to come back as a generic internal error.
- Fixed a bug where create, replace, and update responses omitted one-to-many and many-to-many id arrays.
- OpenAPI and `/docs` now show those id arrays on create, replace, update, and get. Retrieve and list examples include a `relationships` object for `?include=`, with an array of links for to-many relations.
- Fixed a bug where `charter import config --apply` reported database failures as `config.invalid_file`.
- Fixed the reference config so the `admin` role has explicit read, update, and delete permissions. That role has no implicit bypass on `/v1`.

### Security

- Fixed a vulnerability where a revoked or disabled API key kept working for up to 60 seconds.
- Fixed a vulnerability where MCP tool errors included Postgres error text, including constraint details.

## [1.0.0-alpha.4] - 2026-11-12

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `charter upgrade`. With no version, it reads `https://downloads.charterapp.dev/latest.json` and replaces the binary when that release is newer. Pass a version, such as `charter upgrade 1.2.0`, to install that release instead. The command picks the Linux or macOS archive for your machine and checks `SHA256SUMS` before replacing the binary. Homebrew installs still use `brew upgrade --cask charter`.

## [1.0.0-alpha.3] - 2026-11-10

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `charter license set` and `CHARTER_LICENSE_KEY`. The web console, organizations, invitations, and SSO stay off until Charter accepts a signed license key. If Charter can't reach the license server, an accepted key keeps those features on through its grace period.
- Added Homebrew cask publishing for stable, alpha, and beta releases. Run `brew tap snaapi/charter`, then `brew install --cask charter`.

### Changed

- `charter` is now the only binary. It includes the paid features, and a license key turns them on.
- Renamed the Download buttons, nav button, and footer link on charterapp.dev to Install. They still point at `/docs/install/`.
- Renamed the Docs nav label to Documentation, and moved Changelog to the footer. The header now shows Documentation and Install.

### Fixed

- `latest.json` and versioned tarballs now publish at the root of the download host, where `curl | sh` and the Homebrew cask look for them.
- Fixed a path collision on macOS between the Apache `LICENSE` file and the license server project directory. It broke darwin release builds. The project now lives at `license-server/`.

## [1.0.0-alpha.2] - 2026-11-09

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added an OpenTelemetry docs guide for exporting traces, metrics, and logs to an OTLP endpoint. The homepage feature grid now lists OpenTelemetry too.
- Added Laravel-style outbound mail. Set `MAIL_MAILER` to `smtp` or `log`. A `mail` queue job delivers invitations.
- Added Pro organizations, membership, email invitations, and org-scoped OIDC SSO under `/api/orgs`. These come with console pages and the `charter org` CLI. They are on by default, and `CHARTER_DISABLE_ORGANIZATIONS`, `CHARTER_DISABLE_INVITATIONS`, and `CHARTER_DISABLE_SSO` turn them off.
- Documented organizations, invitations, SSO, and mail on charterapp.dev. Pro pricing now lists organizations and invitations. The control plane stays off that page until it ships.
- Added a Requirements docs page for Postgres, `DATABASE_URL`, and the database role privileges Charter needs.
- Added Server-Sent Events on `GET /v1/{resource}` and `GET /v1/{resource}/{id}` when `Accept` prefers `text/event-stream`. The stream sends a JSON:API `snapshot` event, then lifecycle events with the same payload shape as webhooks. The paths are the same as for JSON:API. Only the header changes.
- Added Resource MCP, which lets end users create, read, update, and delete records. It runs over stdio with `charter mcp api` and over HTTP at `/v1/mcp`. Callers authenticate with a `crt_…` API key or a Bearer access token, and Charter checks each call against that user's role and permissions. Admin MCP (`charter mcp` and `/mcp`) still manages the schema. Resource MCP is for agents that use the API as a normal user. `/v1/mcp` allows `CHARTER_BASE_URL` hosts as well as loopback.
- `charter dev` now keeps `charter.toml` in sync with the live registry while it runs. `--no-watch` or `CHARTER_NO_WATCH` turns that off.
- Deleting a resource from the watched config file now drops its data table.

### Changed

- `charter import config` and `charter export` now default to `charter.toml`. `charter export` still will not replace an existing file.
- `charter setup` now writes a Compose Postgres `DATABASE_URL` that matches `compose.yaml`, instead of a SQLite URL. `charter dev` starts Compose Postgres when `DATABASE_URL` is unset or a local Compose URL is unreachable. Every other command that uses the database requires an explicit `DATABASE_URL`.

### Removed

- Removed YAML as a registry config format. `charter import config` and `charter export` use only TOML and refuse `.yaml` and `.yml` paths. The `charter export --format` flag and `CHARTER_EXPORT_FORMAT` are gone.
- Removed SQLite support. Charter now uses only Postgres. `sqlite:` values for `DATABASE_URL` and the `sqlite:./charter.db` default are gone.

### Fixed

- Fixed several org SSO problems. Callback redirects now go only to trusted origins or same-site relative paths. IdP emails must be verified and on the provider's domain list. SSO can't link operator accounts. OIDC discovery, token, and userinfo requests refuse non-public URLs.
- Fixed invitation resend. It now rejects accepted invitations, and a failed token update no longer queues a useless email.
- Fixed several Server-Sent Events problems. `contains`, `starts_with`, and `ends_with` now match the same ILIKE patterns as a JSON:API GET. `neq` and `nin` treat missing or null attributes the way SQL does. The stream redacts out-of-scope `before` and `after` images to null, and it subscribes before reading the snapshot. Resource MCP writes on `charter serve` now publish to the same process-local bus as REST.
- SQLite list filters now use `ESCAPE '\'` with `contains`, `starts_with`, `ends_with`, `like`, and `ilike`. Snapshot rows now agree with SSE matching when the search text includes `%`, `_`, or `\`. A linear-time scan replaced the SSE LIKE matcher, so `like` filters with many wildcards can't stall a worker.
- Fixed a bug where Charter didn't apply `charter.toml` saves while SQLite was writing in the same directory.
- Fixed a bug where registry import and export didn't read SQLite ids stored as text.

## [1.0.0-alpha.1] - 2026-10-16

This is the first public alpha of Charter 1.0 and the first release with a changelog, so this entry lists everything in it. You describe the API once in a YAML or TOML file, and one binary serves MCP, REST, and the CLI. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0. Release binaries don't include the admin console, and there is no Windows build yet.

### Added

- One config file now serves every interface. That covers MCP, a JSON:API REST API under `/v1`, OpenAPI at `/openapi.json` and `/openapi.yaml`, and reference docs at `/docs` and `/llms.txt`.
- Added a built-in MCP server with 21 tools for managing resources, fields, permissions, and webhooks and for reading records. It runs over stdio (`charter mcp`) or HTTP (`/mcp`). Tool calls act as the role set in `CHARTER_MCP_ROLE`.
- Added role-based permissions per action, with field-level and row-level rules and server-filled fields such as `owner_id`.
- Added sign-in with email and password, Google, or GitHub. API keys are hashed and can expire. Access tokens are short-lived (PASETO v4.local), and changing a user's token version revokes them.
- Added the `charter export` and `charter import config` commands. `charter import config` shows a dry run unless you pass `--apply`.
- Added webhooks for record events, with before and after state, wildcard subscriptions, and retries with exponential backoff.
- Added CSV and Excel import that creates resources and fields from uploaded files and loads their rows.
- Added embedded SQLite as the default database, with Postgres available through `DATABASE_URL`.
- Added OpenTelemetry traces and metrics for requests and database queries.
- Added an optional TLS listener, with a separate plaintext port for health checks.
- Added an activity ledger that records schema, auth, and import changes.
- Added CLI commands for resources, fields, permissions, webhooks, users, roles, API keys, admins, and service accounts.
- Added binaries for Linux (x86_64, aarch64) and macOS (Apple silicon, Intel). Install with `curl -fsSL https://charterapp.dev/install.sh | sh` or the Homebrew cask.

### Changed

- `charter --help` now describes Charter as an open source API runtime.
- `charter dev` now prints the address it is bound to when `--host` is not loopback.
- `charter serve` now logs its version at startup.
- Requests to OAuth providers now send a `User-Agent` of `charter/<version>`.