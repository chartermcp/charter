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

See [CONTRIBUTING.md](CONTRIBUTING.md). CI and the release process are in [RELEASE.md](RELEASE.md).

## License

Proprietary. See [LICENSE.md](LICENSE.md).
