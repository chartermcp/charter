# Charter

Charter is for teams who want a REST API without writing a controller for every resource, and for the agents that call and manage that API with them. You describe resources, fields, and rules once, and Charter serves the REST API, an OpenAPI spec, reference docs, roles, and permissions from that definition. There are no hand-written controllers.

> **Status: 1.0.0-alpha.6.** This is the first public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0. Install notes: [charterapp.dev/docs/install](https://charterapp.dev/docs/install/).

## Install

A static binary for Linux and macOS, or the container image. There is no Windows build yet. Rust is only required to build Charter from this repository.

Install script:

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

Homebrew:

```sh
brew install --cask snaapi/charter/charter
```

Container:

```sh
docker pull ghcr.io/snaapi/charter:1.0.0-alpha.6
```

The install script checks the download against the `SHA256SUMS` for that release. Confirm the binary:

```sh
charter --version
```

Upgrade a script install in place with `charter upgrade`. Homebrew stays on `brew upgrade --cask charter`. Pull the container again to upgrade it. Platforms, checksums, and version pins are on the [install page](https://charterapp.dev/docs/install/).

## Run

Postgres is the database. In an empty directory, `charter setup` writes a `.env`, a `.gitignore`, and a Compose file, and `charter dev` starts Postgres when it is down:

```sh
mkdir acme-api && cd acme-api
charter setup --yes
charter dev
```

`charter dev` listens on <http://127.0.0.1:3000> and prints the local URLs:

```
    ✓ REST      http://localhost:3000/v1
    ✓ OpenAPI   http://localhost:3000/openapi.json
    ✓ Docs      http://localhost:3000/docs
    ✓ LLMs      http://localhost:3000/llms.txt
    ✓ MCP       http://localhost:3000/mcp
    ✓ MCP API   http://localhost:3000/v1/mcp
    ✓ Worker    queues: default, imports, webhooks, mail
```

Import a schema. The preview writes nothing until `--apply`:

```sh
charter import config --path ./charter.toml --apply
```

`charter serve` is the production server. `charter setup` also prints the command that registers the MCP server with an agent CLI on your `PATH`. The longer walkthrough is the [quickstart](https://charterapp.dev/docs/quickstart/).

## Docs

Product docs: [charterapp.dev/docs](https://charterapp.dev/docs). Docs for an API you define are served by the runtime at `/docs`.

- [docs/mcp.md](docs/mcp.md) — stdio and HTTP MCP
- [docs/cli-errors.md](docs/cli-errors.md) — CLI error codes and exit statuses
- [.env.example](.env.example) — environment variables

## Contributing

Building and testing this repository needs Rust 1.99 or newer. Running a release binary does not. The server is a [Laravel for Rust](https://laravel.com/rust) application. Framework docs are at [laravel.com/rust/docs](https://laravel.com/rust/docs).

Rust changes need Postgres at `DATABASE_URL`:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Frontend changes also need Node.js 24 (other versions accepted by the `engines` field in `package.json` work too):

```sh
npm ci
npm run types:check
npm run check
npm run build
```

## License

MIT. See [LICENSE.md](LICENSE.md).
