# Charter

The API runtime built for MCP. Define the schema once, and Charter serves MCP, REST, docs, and an OpenAPI spec from that definition. Agents call those resources under the same roles as REST.

Charter is for teams that need a stable API and want AI to help build the backend behind a mobile app, a frontend, or another client.

[Website](https://chartermcp.com) · [Docs](https://chartermcp.com/docs) · [Install](https://chartermcp.com/docs/install) · [Quickstart](https://chartermcp.com/docs/quickstart)

Charter covers the work most APIs share:

- Typed [resources](https://chartermcp.com/docs/resources) with reusable fields, relations, and validation.
- A [REST API](https://chartermcp.com/docs/rest-api) that returns JSON:API records.
- [MCP](https://chartermcp.com/docs/mcp) over stdio for operators and HTTP for agents, under the same roles as REST.
- [Roles and permissions](https://chartermcp.com/docs/roles-and-permissions) that limit fields and rows on every request.
- A [config file](https://chartermcp.com/docs/config-file) you can preview, apply, and export.
- Generated [OpenAPI](https://chartermcp.com/docs/openapi) and live API docs at `/docs`.
- An [operator console](https://chartermcp.com/docs) for resources, records, users, tokens, webhooks, and the audit ledger.
- [Outbound webhooks](https://chartermcp.com/docs/webhooks) that POST signed JSON when a system event matches.
- [Assistant](https://chartermcp.com/docs/assistant), a read-only chat over the records the signed-in user can see.
- Access tokens, password login, and optional [Google, GitHub, and Microsoft sign-in](https://chartermcp.com/docs/sso).
- [OpenTelemetry](https://chartermcp.com/docs/opentelemetry) export when an OTLP endpoint is set.
- One [CLI](https://chartermcp.com/docs/cli) for the server and the registry.

## Install

Install a static binary on Linux or Apple silicon Mac, or pull the container image. Building Charter from this repository needs Rust.

Install script:

```sh
curl -fsSL https://chartermcp.com/install.sh | sh
```

Homebrew:

```sh
brew install --cask chartermcp/charter/charter
```

Container:

```sh
docker pull ghcr.io/chartermcp/charter:1.0.0-rc.1
```

The install script checks the download against `SHA256SUMS` for that release. Confirm the binary:

```sh
charter --version
```

Run the install script again to upgrade a binary install. Homebrew uses `brew upgrade --cask charter`. Pull the container image again to upgrade that. Platforms, checksums, and version pins are on the [install page](https://chartermcp.com/docs/install).

## Run

Charter uses Postgres. `charter new` asks before it writes `compose.yaml`, runs `git init`, copies `.env.example` to `.env`, and starts Postgres. Pass a path to prepare another directory. Charter creates that directory if it does not exist.

```sh
charter new
charter
```

`charter serve` starts the same server. Charter listens on <http://127.0.0.1:8000> and prints:

```
Server running at `http://127.0.0.1:8000`. Press Ctrl+C to stop.
```

For HTTPS, set `--tls-cert` or `SERVER_TLS_CERT` on `charter serve`. Leave those unset for plain HTTP, including behind a reverse proxy. See [TLS](https://chartermcp.com/docs/tls).

REST is at `/v1`, OpenAPI at `/openapi.json`, docs at `/docs`, MCP at `/mcp`, and the agent index at `/llms.txt`. Markdown copies of the docs pages use a `.md` suffix. `/llms-full.txt` is the complete Markdown guide.

The release binary includes the HTML UI, so `/docs`, `/login`, and `/console` work when you start the process outside this repository. Set `APP_BASE_PATH` when those files should load from a custom directory.

Import a schema with `charter config:import`. The preview writes nothing until you pass `--apply`:

```sh
charter config:import --path ./charter.toml --apply
```

`charter mcp:instructions` prints the command that registers the MCP server with an agent CLI on your `PATH`. The longer walkthrough is the [quickstart](https://chartermcp.com/docs/quickstart).

## Documentation

Product docs live in [docs/](docs/) and are published at [chartermcp.com/docs](https://chartermcp.com/docs). If you are new to Charter, start with the [installation guide](https://chartermcp.com/docs/install) and the [quickstart](https://chartermcp.com/docs/quickstart). Docs for an API you define are served by the running process at `/docs`.

- [docs/](docs/): product documentation for chartermcp.com/docs
- [docs/mcp.md](docs/mcp.md): stdio and HTTP MCP
- [docs/errors.md](docs/errors.md): REST, CLI, and MCP error codes
- [.env.example](.env.example): environment variables, including `CHARTER_DISABLE_LLMS` and the `CHARTER_LLMS_*` overrides

## Contributing

Building and testing this repository needs Rust 1.99 or newer. A release binary runs without Rust. The server is a [Laravel for Rust](https://laravel.com/rust) application. Framework docs are at [laravel.com/rust/docs](https://laravel.com/rust/docs).

Rust changes need Postgres at `DATABASE_URL`:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Frontend changes also need Node.js 24. Other versions accepted by the `engines` field in `package.json` work too:

```sh
npm ci
npm run types:check
npm run check
npm run build
```

End-to-end tests live in `tests/e2e` and also need Postgres. They run as part of `cargo test`. Filter them with `cargo test --test e2e`. Each test creates its own database, so the `DATABASE_URL` user must be allowed to `CREATE DATABASE`.

Console browser tests live in `tests/e2e/console` and use Playwright. They need Postgres, a built frontend, and Chromium:

```sh
npx playwright install chromium
npm run test:e2e:console
```

That script builds assets, compiles `charter`, then runs the browser suite. Filter with `npx playwright test --config tests/e2e/console/playwright.config.ts -g 'guest'`.

CI runs on CircleCI for pull requests and pushes to `develop`. The Rust checks job runs `cargo test`, which includes `tests/e2e`. A separate Console e2e tests job installs Chromium and runs `npm run test:e2e:console` against Postgres. GitHub Actions CI and Release stay disabled. Set the CircleCI project trigger to "PR opened or pushed to, default branch and tag pushes".

To cut a release, bump `Cargo.toml` and `CHANGELOG.md`, then publish a `vX.Y.Z` GitHub Release whose tag matches `Cargo.toml`. Mark alpha, beta, and rc releases as pre-releases. Publishing the release starts the CircleCI release workflow. CircleCI builds Linux musl and Apple silicon macOS binaries, then waits for approval on `hold_release`. After you approve, it attaches the tarballs, `SHA256SUMS`, and the cosign bundle to the release, publishes `ghcr.io/chartermcp/charter`, and updates the Homebrew cask. Confirm the GitHub Release assets, the GHCR image, and the Homebrew cask when the pipeline finishes.

Keep immutable releases off. GitHub locks assets at publish time, and CircleCI attaches the binaries after publish. The tagged commit needs a successful CircleCI `ci` workflow on `develop`. If a publish fails, start a new CircleCI pipeline on `develop` with `release_tag` set to that tag, for example `v1.0.0-rc.1`. You can also redeliver the GitHub `release` webhook for the published event. Those runs check out `develop`, then the helper checks out the existing tag, so `v1.0.0-rc.1` can still be rebuilt. A retry replaces assets already on the release. Approve `hold_release` again after the rebuild.

CircleCI release jobs need `GITHUB_TOKEN`, `HOMEBREW_TAP_GITHUB_TOKEN`, and `CIRCLE_TOKEN`.

GitHub App already sends pushes and pull requests to CircleCI. Release events need a custom webhook. Add that trigger after this config is on `develop`. In CircleCI Project Settings, open Project Setup and click Custom webhook + on `build-and-test`. Set the event name to `github-release-published`, the event source to `github`, and the branch to `develop`. After Save, copy the webhook URL CircleCI shows, including `?secret=`. On GitHub, add a repository webhook with that URL as the Payload URL, content type `application/json`, and Releases as the only event. Leave the existing All pushes trigger in place for CI.

## License

Proprietary. See [LICENSE.md](LICENSE.md).
