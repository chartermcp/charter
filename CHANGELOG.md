# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Before 1.0.0 there is no compatibility promise between releases.

## [Unreleased]

### Added

- `charter version` prints the Charter version and looks up GitHub Releases for a newer build. If the lookup fails, the command still prints the local version.
- Added usage metrics for every Assistant run in the console and the terminal. Each run records its provider, model, outcome, model and tool calls, tokens, text lengths, and timing. Charter stores these metrics in the database and exports them on `assistant.run` and `assistant.tool` spans. They leave out prompts, answers, and tool data.

### Changed

- The published container image now carries GHCR labels for the source repository, description, and license. Multi-arch indexes include the same metadata so the package page can show it.

### Fixed

- `charter --version` prints the Charter version on a fresh install, without connecting to Postgres.

## [1.0.0-rc.1] - 2026-12-28

First public release candidate. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Removed

- Removed the Intel Mac release binary. Releases, the install script, and the Homebrew cask ship macOS on Apple silicon.

### Fixed

- Fixed the Homebrew publish job so `gh` can download the release archives without a checkout.

## [1.0.0-beta.7] - 2026-12-27

First public beta of this rewrite. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added the operator console at `/console`. It is for users with `CHARTER_ADMIN_ROLE`. Other signed-in users go to `/account`. `CHARTER_DISABLE_CONSOLE=true` hides the console.
- Added Assistant, a read-only chat at `/console/assistant` that answers questions about resources and records. Its tools follow the signed-in user's permissions. Saved conversations keep each run's reasoning, tool calls, and results. You can stop a run and continue later.
- Added provider keys for Assistant. Anyone with console access can save personal keys and manage the system keys everyone shares. `CHARTER_AI_KEY_OVERRIDE=true` ignores saved keys and uses the ones in the environment. `CHARTER_AI_DISABLED_PROVIDERS` lists providers to leave out. Ollama is offered once you set `OLLAMA_URL`, `OLLAMA_API_KEY`, or `AI_PROVIDER=ollama`, or save an Ollama key.
- Added a switch in Assistant's settings that turns it off for everyone. `CHARTER_DISABLE_AI=true` does the same from the environment.
- Added `charter assistant`, the same chat in the terminal. It uses system keys or keys from the environment, and reads the records that the `CHARTER_ADMIN_ROLE` role can read. Its conversations are separate from the console's. Ctrl-C stops a run, and `/steps` shows what the last run did. It still works when `CHARTER_DISABLE_CONSOLE=true`.
- Added Try it on `/docs`. Log in from the docs to store a token for those requests. Relation fields use a picker, including `GET /v1/auth_users` for signed-up accounts.
- Added `sensitive = true` on field definitions. Stored values are encrypted with `APP_KEY` inside the existing `data` JSON, and `APP_PREVIOUS_KEYS` can still decrypt them. Default REST, MCP, console, and Assistant reads return `"••••••••"` when a value is stored, or `null` when it is empty. Reveal requires field read permission, an explicit request (`?reveal=true`, `?reveal_sensitive=true`, `X-Reveal-Secrets: true`, MCP `reveal: true`, or console `?reveal=true`), and `CHARTER_REVEAL_SECRETS=true`. When that variable is false or unset, reveal is ignored. Assistant never reveals. Unique, searchable, sortable, client filters and sort, and permission filters and checks are refused on sensitive fields. `is_null` and `is_not_null` still work. Relation fields cannot be sensitive, and `generatedFrom` cannot involve them. Writing `"••••••••"` is refused. A `PATCH` that omits the field leaves the ciphertext unchanged. The ledger redacts sensitive fields.
- Added `/login`, `/register`, and `/account`. A signed-in user can change name and email, change password, and create or revoke their own access tokens.
- Added Microsoft sign-in, alongside Google and GitHub, when `CHARTER_AUTH_MODE=sso`.
- Added built-in `auth_users` as a relation target for signed-up accounts. The name is reserved, so it cannot be created as a resource. Config export keeps relations that point at `auth_users`.
- Added `refTable` on permission `in` / `nin` filters so a role can match membership in a related table. `claimField` scopes the related rows.
- Added `_or` groups inside one permission's `filters`.
- Added `charter new`. It asks before it writes `compose.yaml`, runs `git init`, copies `.env.example` to `.env`, and starts Postgres. Pass a path to prepare another directory.
- Added `charter key:generate`. It writes `APP_KEY` into `.env`. `--show` prints a key without changing the file. `--force` replaces an existing key.
- Added `charter mcp:stdio` for local registry tools, and `charter mcp:instructions` to print the commands that register that server with common MCP clients.
- Added `charter license:status`. It prints the host class, cached license result, and last check time.
- Added Markdown twins of the `/docs` pages. `CHARTER_DISABLE_DOCS=true` hides runtime `/docs`.
- Added a Release workflow. Publishing a GitHub Release, including from the GitHub UI, builds Linux and macOS binaries, publishes `ghcr.io/chartermcp/charter`, attaches the tarballs and `SHA256SUMS` to that release, and updates the Homebrew cask. Drafts do not start the workflow. Release artifacts are attested and `SHA256SUMS` is signed.

### Changed

- Charter is now a Laravel for Rust application. Management commands use names such as `resources:list`, `fields:create`, `config:import`, `config:export`, `tokens:create`, and `ledger:list`. `charter` with no command, and `charter serve`, listen on `127.0.0.1:8000`. Health is `GET /up`. Pending migrations run on boot unless `CHARTER_AUTO_MIGRATE=false`.
- HTTP MCP is `/mcp` and requires `Authorization: Bearer <token>`. Holders of `CHARTER_ADMIN_ROLE` (default `admin`) get the registry tools. Other tokens get record tools for the resources their roles can use. `charter mcp:stdio` offers registry tools only.
- API auth uses access tokens. Issue one with `charter tokens:create`, `POST /api/auth/token`, or, after a web login, `POST /api/auth/token/session`. Revoke with `charter tokens:revoke` or `DELETE /api/auth/token`. Tokens expire after `CHARTER_TOKEN_TTL` seconds (default 30 days).
- Sign-up is off by default. Set `CHARTER_ALLOW_SIGNUP=true` to allow `POST /api/users` and `/register`. `CHARTER_DEFAULT_ROLE` names the role given to new users. A signed-in caller can `GET` or `PATCH /api/user` and, in password mode, `PUT /api/user/password`.
- `CHARTER_AUTH_MODE` is `password` (default) or `sso`. In `sso` mode, password login and `POST /api/auth/token` are hidden.
- `/v1` writes now require `Content-Type: application/vnd.api+json`.
- `/api` writes now accept `application/json` only.
- `GET /v1` now lists the enabled resources the caller can read.
- License uses `CHARTER_LICENSE`, an opaque token. `charter new` fills a blank value. Private hosts skip the remote check. On a public host Charter asks `CHARTER_LICENSE_VERIFY_URL` (default `https://chartermcp.com/api/licenses/verify`) whether the token is valid for that host. An unlicensed public host still serves REST, MCP, docs, and the console. Operators see a log warning and a console banner.
- `charter serve` can terminate TLS. Set `--tls-cert` / `SERVER_TLS_CERT` and `--tls-key` / `SERVER_TLS_KEY`. Use a PEM file path or PEM text. If you omit the key, Charter reads it from the cert file. The port then speaks HTTPS only. Set `--tls-client-ca` / `SERVER_TLS_CLIENT_CA` to require a client certificate signed by that CA. Leave TLS unset for plain HTTP, including behind a reverse proxy or load balancer.
- Webhooks now subscribe to system events from the catalog, including `record.*`. The CLI and the console can manage endpoints, deliveries, pings, and retries. MCP can list them. Charter signs with `CHARTER_WEBHOOK_SECRET` unless a webhook sets `secretEnv`. Header values are environment variable names, and export writes those names only. On boot, Charter warns when a referenced environment variable is missing. `charter new` fills a blank `CHARTER_WEBHOOK_SECRET`.
- `/llms.txt` and `/llms-full.txt` are generated from the live registry. `CHARTER_LLMS_TITLE` and `CHARTER_LLMS_SUMMARY` replace the generated heading and summary. `CHARTER_LLMS_PATH` and `CHARTER_LLMS_FULL_PATH` serve operator files instead. `CHARTER_DISABLE_LLMS=true` hides those routes.
- `/llms.txt`, `/llms-full.txt`, Markdown docs twins, and OpenAPI documents are cached for `CHARTER_DOCS_CACHE_TTL` seconds (default 30). Set it to `0` to render those responses on every request. Resource, field, permission, and role edits drop the cache immediately.
- `charter config:import` still previews unless `--apply` is passed. `--prune` also needs `--yes`. After a prune that deletes resources, restart `charter serve` so routes match.
- `?include=` is refused with "`include` is not supported yet".
- Permission actions are `create`, `read`, `update`, and `delete`.
- Product docs and install links use chartermcp.com.
- The project license is the Snaapi license in `LICENSE.md`.

### Removed

- Removed hashed API keys (`crt_…`) and the `api-keys` commands. Callers send an access token.
- Removed Resource MCP at `/v1/mcp` and `charter mcp api`. Record tools live on `/mcp`.
- Removed CSV and Excel import, organizations, invitations, and org SSO.
- Removed Server-Sent Events on `/v1`.
- Removed `charter setup`, `charter dev`, `charter upgrade`, and `charter work`.
- Removed `CHARTER_SETUP_TOKEN` and `/setup`.
- Removed `charter license set`, `charter license refresh`, and `CHARTER_LICENSE_KEY`.
- Removed binding `uniqueWith`.
- Removed the `/healthz` check. Health is `GET /up`.

### Fixed

- Fixed a bug where updates and deletes ignored the caller's read filters. A row that `GET` hides is 404 on `PATCH`, `PUT`, and `DELETE` too.
- Fixed a bug where permission `nin` filters skipped missing and null values. They now match those values, the same way a client `nin` query does.
- Fixed a bug where writes accepted relation ids that do not belong to a live related record.
- Fixed a bug where permission row filters that use `gt`, `gte`, `lt`, or `lte` compared numbers as text. "`views` at most 5000" let through 12000 and hid 900. Records with a missing or non-numeric value don't match. Existing rules need no edits, but some people may see different records after upgrading.
- Fixed a bug where permission row filters that use `eq`, `neq`, `in`, or `nin` treated 5 and 5.0 as different numbers. A "not equal to 5" rule used to let 5.0 through, and an "equals 5" rule hid it.
- Fixed a bug where saving a record overwrote fields the role can write but not read. The console form cleared them or reset them to defaults, and so did `PUT /v1/{resource}/{id}` when the request left them out. The form now sends only the fields you change, and `PUT` keeps omitted fields the caller cannot read. A required field the role cannot read no longer blocks the save.
- Fixed a bug where relation dropdowns and record counts on the console's resource and record pages ignored the signed-in user's read permission. They now leave out records that a row filter hides, and dropdown labels use only fields the user can read. Without read access to the related resource, the dropdown is empty.
- Fixed a bug where editing a `datetime` field in the console shifted it by the browser's UTC offset. The form now shows and saves these fields in UTC.
- Fixed a bug where `timestamp` fields in the console used a date picker. The picker showed them as empty and could not save them. Those fields now have a number input.
- Fixed a bug where `fields=` rejected `id`, `created_at`, and `updated_at`. Records always include those system columns, even when a role's read fields omit them.
- Fixed a bug where HTML routes such as `/docs`, `/login`, and `/console` failed when the `charter` binary started outside a source tree. Views and built frontend assets are packed into the binary and unpacked when the current directory has no `resources/views`.
- Fixed generated create examples so they respect `min_value` together with `multiple_of`, and so they use unique email and SKU samples. Markdown create docs mark a field required only when runtime requires it.
- Show docs now list `fields`, `reveal`, and `reveal_sensitive`. Read-only resources omit unused OpenAPI write schemas. `OPTIONS` on a read-only collection advertises only `GET` and `HEAD`.
- Unknown Markdown docs URLs now 404 as Markdown. Public `/docs` responses share the cookieless CORS policy of `/llms.txt`.
- `/console/resources` now lists every resource. Relation pickers search the full related set, and they label customers by `full_name`.

### Security

- Sign-up, login, and token issue are limited to 10 requests per minute. A throttled `/api` or `/v1` call returns a JSON:API `429` with code `too_many_requests`.

## [1.0.0-alpha.6] - 2026-12-01

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `CHARTER_SETUP_TOKEN` on `charter serve`. With that secret, `/setup` creates the first operator and shows an API key once. The secret cannot be used again. When the variable is unset, `/setup` is not served.
- Added `uniqueWith` on bindings. It makes a unique index cover sibling JSON keys (for example `name` unique with `user_id`), so the same label can exist for different owners.
- Permission checks accept operator `in` with a `values` (or `value`) array. On PATCH, only keys the client wrote are checked. A role can allow `parse_status=pending` for retries without resetting that field on every update.
- Added `examples/pocket.toml`, a Pocket-style items/tags schema with relation filters, per-owner unique tags, URL patterns, and separate parser vs user write rules.
- Docs pages on charterapp.dev now have a Copy page control (Markdown, page link, ChatGPT, or Claude). Each article is also available as raw Markdown at `/docs/{slug}.md`.

### Changed

- System columns `created_at`, `updated_at`, and `id` work in `_sort`, filters, and `fields=` without declaring them as resource fields.
- Pattern validation rules accept optional `flags` (currently `i` for case-insensitive).
- The homepage now treats `charter.toml` as one option for version control and GitOps, not the only way to change the API.
- The quickstart now starts a local project from one `compose.yaml` that runs Charter and Postgres together. The published port binds `127.0.0.1` so the seeded password and API key stay on this machine.
- The OpenTelemetry docs now list the metric names Charter emits (`charter.http.*`, `charter.db.*`, and `csv.import.*`), including attributes.

### Fixed

- Fixed a bug where filters on many-to-many and one-to-many relation fields matched an empty JSON `data` key instead of junction or child membership. `tags__eq` / `tags__in` now return linked rows.
- Fixed a bug where create skipped a binding's `defaultValue` when that field was outside the role's create allow-list. Values such as `parse_status=pending` are now set on insert even when users cannot write the field.

## [1.0.0-alpha.5] - 2026-11-14

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `one-to-one`, `one-to-many`, and `many-to-many` relation fields, in addition to `many-to-one`. You declare the cardinality; Charter creates the uniqueness, inverse foreign keys, and hidden junction tables.
- Added `GET /.well-known/api-catalog`, a linkset that points clients at `/openapi.json` and `/openapi.yaml`. `HEAD` on that path returns a `Link` header with `rel="api-catalog"`. `/docs` and `/llms.txt` appear in the linkset only when those routes are on. `--no-openapi` removes the catalog with the spec.

### Changed

- Docs headings now include a permalink.

### Fixed

- `?include=` relationship keys now use the relation alias when one is set. A field `kiln_id` with alias `kiln` is `relationships.kiln`, matching the docs. The field name is still the key when there is no alias.
- Resource MCP now reports unique, foreign-key, not-null, and check failures as invalid parameters, with the same wording as REST and without the stored value. Those used to come back as a generic internal error.
- Fixed a bug where create, replace, and update responses omitted one-to-many and many-to-many id arrays.
- Fixed OpenAPI and `/docs` so those id arrays appear on create, replace, update, and get. Retrieve and list examples include a `relationships` object for `?include=`, with an array of links for to-many relations.
- Fixed a bug where `charter import config --apply` reported database failures as `config.invalid_file`.
- Fixed the reference config so role `admin` has explicit read, update, and delete permissions. That role has no implicit bypass on `/v1`.

### Security

- Fixed a vulnerability where a revoked or disabled API key kept working for up to 60 seconds.
- Fixed a vulnerability where MCP tool errors included Postgres error text, including constraint details.

## [1.0.0-alpha.4] - 2026-11-12

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `charter upgrade`. With no version it reads `https://downloads.charterapp.dev/latest.json` and replaces this binary when that release is newer. Pass a version, such as `charter upgrade 1.2.0`, to install that release instead. The command picks the Linux or macOS archive for this machine and checks `SHA256SUMS` before replacing the binary. Homebrew installs still use `brew upgrade --cask charter`.

## [1.0.0-alpha.3] - 2026-11-10

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added `charter license set` and `CHARTER_LICENSE_KEY`. The web console, organizations, invitations, and SSO stay off until a signed license key is accepted. An accepted key keeps those features on through its grace period when the license server cannot be reached.
- Added Homebrew cask publishing for stable, alpha, and beta releases (`brew tap snaapi/charter` then `brew install --cask charter`).

### Changed

- `charter` is now the only binary. Paid features ship in that binary and turn on from a license key.
- Renamed the charterapp.dev Download buttons, nav CTA, and footer link to Install. They still point at `/docs/install/`.
- Renamed the Docs nav label to Documentation, and moved Changelog to the footer. The header now shows Documentation and Install.

### Fixed

- Fixed release downloads so `latest.json` and versioned tarballs publish at the download host root that `curl | sh` and the Homebrew cask request.
- Fixed a macOS path collision between the Apache `LICENSE` file and the license server project directory that broke darwin release builds. The project now lives at `license-server/`.

## [1.0.0-alpha.2] - 2026-11-09

Still a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

### Added

- Added an OpenTelemetry docs guide for exporting traces, metrics, and logs to an OTLP endpoint, and listed OpenTelemetry on the homepage feature grid.
- Added a Laravel-shaped outbound mail stack (`MAIL_MAILER` = `smtp` | `log`) with a `mail` queue job for invitation delivery.
- Added Pro organizations, membership, email invitations, and org-scoped OIDC SSO under `/api/orgs`, with console pages, `charter org` CLI, and `CHARTER_DISABLE_ORGANIZATIONS`, `CHARTER_DISABLE_INVITATIONS`, and `CHARTER_DISABLE_SSO` (default on).
- Documented organizations, invitations, SSO, and mail on charterapp.dev. Pro pricing now lists organizations and invitations; control plane stays off the page until that feature ships.
- Added a Requirements docs page for Postgres, `DATABASE_URL`, and the database role privileges Charter needs.
- Added Server-Sent Events on `GET /v1/{resource}` and `GET /v1/{resource}/{id}` when `Accept` prefers `text/event-stream`. The stream sends a JSON:API `snapshot` event, then lifecycle events with the same payload shape as webhooks. Paths stay the same as JSON:API; only the header changes.
- Added Resource MCP for end-user record CRUD: `charter mcp api` (stdio) and HTTP `/v1/mcp`, authenticated with a `crt_…` API key or Bearer access token and checked against that user's role and permissions. Admin MCP (`charter mcp` / `/mcp`) still shapes the schema; Resource MCP is for agents that use the API as a normal user. `CHARTER_BASE_URL` hosts are allowed on `/v1/mcp` alongside loopback.
- Added support for mirroring `charter.toml` with the live registry while `charter dev` runs. `--no-watch` or `CHARTER_NO_WATCH` turns that off.
- Added support for dropping a resource's data table when that resource is deleted from the watched config file.

### Changed

- `charter import config` and `charter export` now default to `charter.toml`. `charter export` still will not replace an existing file.
- `charter setup` now writes a Compose Postgres `DATABASE_URL` (matching `compose.yaml`) instead of a SQLite URL. `charter dev` starts Compose Postgres when `DATABASE_URL` is unset or a local Compose URL is unreachable. Every other database-backed command requires an explicit `DATABASE_URL`.

### Removed

- Removed YAML as a registry config format. `charter import config` and `charter export` read and write TOML only, and a `.yaml` or `.yml` path is refused. The `charter export --format` flag and `CHARTER_EXPORT_FORMAT` are gone.
- Removed SQLite support. `sqlite:` `DATABASE_URL` values and the `sqlite:./charter.db` default are gone; Charter uses Postgres only.

### Fixed

- Fixed org SSO so callback redirects honor trusted origins (or same-site relative paths), IdP emails must be verified and on the provider domain list, operator accounts cannot be linked through SSO, and OIDC discovery/token/userinfo requests refuse non-public URLs.
- Fixed invitation resend so accepted invitations are rejected and a failed token update does not queue a useless email.
- Fixed Server-Sent Events list filters so `contains` / `starts_with` / `ends_with` match the same ILIKE patterns as JSON:API GET, `neq` / `nin` treat missing or null attributes like SQL, out-of-scope `before` / `after` images are redacted to null, the stream subscribes before the snapshot read, and Resource MCP writes on `charter serve` publish to the same process-local bus as REST.
- Fixed SQLite list filters to use `ESCAPE '\'` with `contains` / `starts_with` / `ends_with` / `like` / `ilike` so snapshot rows agree with SSE matching when the needle includes `%`, `_`, or `\`, and replaced the SSE LIKE matcher with a linear-time scan so wildcard-dense `like` filters cannot stall a worker.
- Fixed a bug where `charter.toml` saves weren't being applied while SQLite was writing in the same directory.
- Fixed a bug where registry import and export weren't reading SQLite ids stored as text.

## [1.0.0-alpha.1] - 2026-10-16

The first public alpha of Charter 1.0, and the first release with a changelog, so this entry lists everything in it. You describe the API once in a YAML or TOML file; one binary serves MCP, REST, and the CLI. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0. Release binaries don't include the admin console, and there is no Windows build yet.

### Added

- Added support for serving every interface from one config file: MCP, a JSON:API REST API under `/v1`, OpenAPI at `/openapi.json` and `/openapi.yaml`, and reference docs at `/docs` and `/llms.txt`.
- Added a built-in MCP server with 21 tools for shaping resources, fields, permissions, and webhooks and reading records, over stdio (`charter mcp`) or HTTP (`/mcp`). Tool calls act as the role set in `CHARTER_MCP_ROLE`.
- Added role-based permissions per action, with field-level and row-level rules and server-filled fields such as `owner_id`.
- Added email/password and Google/GitHub sign-in, hashed API keys with optional expiry, and short-lived access tokens (PASETO v4.local) that are revoked when a user's token version changes.
- Added the `charter export` and `charter import config` commands. `charter import config` shows a dry run until `--apply` is passed.
- Added webhooks for record events, with before/after state, wildcard subscriptions, and retries with exponential backoff.
- Added CSV and Excel import that creates resources and fields from uploaded files and loads their rows.
- Added embedded SQLite by default, and Postgres support via `DATABASE_URL`.
- Added OpenTelemetry traces and metrics for requests and database queries.
- Added an optional TLS listener, with a separate plaintext port for health checks.
- Added an activity ledger that records schema, auth, and import changes.
- Added CLI commands for resources, fields, permissions, webhooks, users, roles, API keys, admins, and service accounts.
- Added binaries for Linux (x86_64, aarch64) and macOS (Apple silicon, Intel), installable with `curl -fsSL https://charterapp.dev/install.sh | sh` or the Homebrew cask.

### Changed

- `charter --help` now describes Charter as an open source API runtime.
- `charter dev` now prints the address it is bound to when `--host` is not loopback.
- `charter serve` now logs its version at startup.
- Requests to OAuth providers now send a `User-Agent` of `charter/<version>`.