# Charter

The API runtime built for MCP.

[Website](https://chartermcp.com) · [Docs](https://chartermcp.com/docs) · [Install](https://chartermcp.com/docs/install) · [Quickstart](https://chartermcp.com/docs/quickstart)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark/console-overview.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/light/console-overview.png">
  <img alt="Charter console overview with record counts, connection details, and records created over time" src="docs/screenshots/light/console-overview.png">
</picture>

*Product walkthrough coming soon. The screenshot above stands in until that video is ready.*

> **Status: 1.0.0-beta.7.** The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0. Install notes: [chartermcp.com/docs/install](https://chartermcp.com/docs/install).

## About Charter

Charter is the API runtime built for MCP. Shape the schema once, and Charter serves MCP, the REST endpoints, docs, and an OpenAPI spec from that definition. Agents then call those resources under the same roles as REST.

It is for teams that need a stable API and want AI to speed up the backend behind a mobile app, a frontend, or another client.

Charter handles the work most APIs share, such as:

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

A static binary for Linux and macOS, or the container image. There is no Windows build yet. Rust is only required to build Charter from this repository.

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
docker pull ghcr.io/chartermcp/charter:1.0.0-beta.7
```

The install script checks the download against the `SHA256SUMS` for that release. Confirm the binary:

```sh
charter --version
```

Homebrew stays on `brew upgrade --cask charter`. Pull the container again to upgrade it. Platforms, checksums, and version pins are on the [install page](https://chartermcp.com/docs/install).

## Run

Postgres is the database. `charter new` asks before it writes `compose.yaml`, runs `git init`, copies `.env.example` to `.env`, and starts Postgres. Pass a path to prepare another directory; Charter creates it when it does not exist. Then serve:

```sh
charter new
charter
```

`charter serve` starts the same server. `charter` listens on <http://127.0.0.1:8000> and prints:

```
Server running at `http://127.0.0.1:8000`. Press Ctrl+C to stop.
```

REST is at `/v1`, OpenAPI at `/openapi.json`, docs at `/docs`, MCP at `/mcp`, and the agent index at `/llms.txt`. Markdown twins of the docs pages use a `.md` suffix, and `/llms-full.txt` is the complete Markdown guide. The release binary carries the HTML UI, so `/docs`, `/login`, and `/console` work even when the process starts outside this repository. Set `APP_BASE_PATH` only when you want those files loaded from a custom directory.

Import a schema. The preview writes nothing until `--apply`:

```sh
charter config:import --path ./charter.toml --apply
```

`charter mcp:instructions` prints the command that registers the MCP server with an agent CLI on your `PATH`. The longer walkthrough is the [quickstart](https://chartermcp.com/docs/quickstart).

## Learning Charter

Charter has [documentation](https://chartermcp.com/docs) for install, the schema, and each surface the runtime serves. If you are new to Charter, start with the [installation guide](https://chartermcp.com/docs/install) and the [quickstart](https://chartermcp.com/docs/quickstart). The website serves those pages from [docs/](docs/). Docs for an API you define are served by the runtime at `/docs`.

- [docs/](docs/) — product documentation for chartermcp.com/docs
- [docs/mcp.md](docs/mcp.md) — stdio and HTTP MCP
- [docs/errors.md](docs/errors.md) — REST, CLI, and MCP error codes
- [.env.example](.env.example) — environment variables, including `CHARTER_DISABLE_LLMS` and the `CHARTER_LLMS_*` overrides

## Contributing

Building and testing this repository needs Rust 1.99 or newer. Running a release binary does not. The server is a [Laravel for Rust](https://laravel.com/rust) application. Framework docs are at [laravel.com/rust/docs](https://laravel.com/rust/docs).

Rust changes need Postgres at `DATABASE_URL`:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

End-to-end tests live in `tests/e2e` and also need Postgres. They run as part of `cargo test`. Filter them with `cargo test --test e2e`. Each test creates its own database, so the `DATABASE_URL` user must be allowed to `CREATE DATABASE`.

Console browser tests live in `tests/e2e/console` and use Playwright. They need Postgres, a built frontend, and Chromium:

```sh
npx playwright install chromium
npm run test:e2e:console
```

That script builds assets, compiles `charter`, then runs the browser suite. Filter with `npx playwright test --config tests/e2e/console/playwright.config.ts -g 'guest'`.

CI runs on pull requests and on pushes to `main` and `develop`. The Rust job runs `cargo test`, which includes `tests/e2e`. A separate console e2e job installs Chromium and runs `npm run test:e2e:console` against Postgres.

A `vX.Y.Z` tag that matches `Cargo.toml` starts the Release workflow. It builds Linux musl and macOS binaries, publishes `ghcr.io/chartermcp/charter`, attaches the tarballs and `SHA256SUMS` to the GitHub Release, and updates the Homebrew cask.

Frontend changes also need Node.js 24 (other versions accepted by the `engines` field in `package.json` work too):

```sh
npm ci
npm run types:check
npm run check
npm run build
```

## License

Proprietary. See [LICENSE.md](LICENSE.md).
