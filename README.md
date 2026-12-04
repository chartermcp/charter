# Charter

Charter is a CLI-first API runtime. You describe resources, fields, and rules once, and Charter serves the REST API, an OpenAPI spec, reference docs, roles, and permissions from that definition. There are no hand-written controllers. One binary runs local development and production, whether a person or an agent is driving it.

> **Status: 1.0.0-alpha.6.** This is a public alpha. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0. See [CHANGELOG.md](CHANGELOG.md).

## Install

Release builds install from the Homebrew tap. Alpha and beta releases are published there too. The cask downloads the size-optimized tarball from `downloads.charterapp.dev`.

```sh
brew tap snaapi/charter
brew install --cask charter
```

Without Homebrew (set `CHARTER_VERSION=1.0.0-alpha.6` to pin a version):

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

Update that install in place with `charter upgrade`. Homebrew installs stay on `brew upgrade --cask charter`.

Container image (prereleases only get their exact version tag; `latest` tracks stable releases):

```sh
docker pull ghcr.io/snaapi/charter:1.0.0-alpha.6
```

From a checkout, `just install` builds a local binary. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Run

Postgres is the database. `charter serve` listens for HTTP. For a laptop, `charter setup` writes a Compose file and a `DATABASE_URL`, and `charter dev` starts that Postgres service when it is not already up, seeds an admin, and prints a curl command.

```sh
charter setup --yes
charter dev
```

```sh
charter serve
```

Credentials written by `charter setup` are for local development only. The admin console, organizations, invitations, and SSO turn on when a license key checks out. Without one, those routes stay off.

Import a schema, or let an agent build it over MCP:

```sh
charter import config --path examples/config.toml --apply
```

`charter setup` also prints the command that registers the MCP server with an agent CLI it finds on `PATH`.

## Docs

Product docs: [charterapp.dev/docs](https://charterapp.dev/docs). The site source is [`www/`](www/). Docs for an API you define are served by the runtime at `/docs`.

- [CHANGELOG.md](CHANGELOG.md) — release notes
- [CONTRIBUTING.md](CONTRIBUTING.md) — DCO sign-off and the local `just ok` gate
- [SECURITY.md](SECURITY.md) — how to report vulnerabilities
- [docs/env-vars.md](docs/env-vars.md) — environment variables
- [docs/cli-errors.md](docs/cli-errors.md) — CLI error codes and exit statuses
