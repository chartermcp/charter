By the end of this page you will have a live API on `http://127.0.0.1:8000`.

## What you need

- The `charter` binary from [Install](/docs/install)
- Docker Engine and the `docker compose` plugin, so `charter new` can start Postgres

Confirm both:

```sh
charter --version
docker --version
docker compose version
```

## Create the project

```sh
charter new
charter
```

`charter new` asks before it writes `compose.yaml`, runs `git init`, copies `.env.example` to `.env`, fills blank `APP_KEY`, `CHARTER_LICENSE`, and `CHARTER_WEBHOOK_SECRET` values, and starts Postgres. The copied environment uses the database cache and queue. Pass a path to prepare another directory. `charter` and `charter serve` listen on `http://127.0.0.1:8000`. Both start a worker for queued webhooks.

REST is at `/v1`, OpenAPI at `/openapi.json`, docs at `/docs`, and MCP at `/mcp`. Health is `GET /up`. HTTP MCP needs an access token. Local Admin MCP uses `charter mcp:stdio`.

> [!INFO]
> Production uses `charter serve`. See [Deploy with Docker](/docs/docker).

## Connect an agent

Print the registration commands for this checkout and paste the one for your client:

```sh
charter mcp:instructions
```

`mcp:stdio` serves registry tools over stdin and stdout. The client has to start it from the project directory. `mcp:instructions` wraps that for you.

Paste a prompt like this into the client and let the agent build the API with Admin MCP tools. The [MCP](/docs/mcp) page lists every tool.

```
Build a small library API with Charter Admin MCP.

Resources:
- books: title (required, searchable), author (required), isbn (unique string), published_year (number), available (boolean, default true)
- loans: book_id (relation to books), borrower_name (required), borrowed_at (datetime), returned_at (optional datetime)

Permissions:
- role librarian: full create, read, update, and delete on books and loans
- role member: read books; create and read loans

Create the resources, fields, and permissions with the MCP tools. Do not write application code. When you finish, summarize what you created.
```

## View the API

Open the live docs and OpenAPI document while Charter is running:

- `http://127.0.0.1:8000/docs` for try-it forms for your resources
- `http://127.0.0.1:8000/openapi.json` for the OpenAPI specification

## Review and commit

Export the live definition, check the resources, fields, and permissions the agent added, then commit `charter.toml`. Leave `.env` untracked. `config:export` will not replace a file that already exists.

```sh
charter config:export
```

To apply a file you already have:

```sh
charter config:import --path ./charter.toml --apply
```

## Next steps

- [Config file](/docs/config-file)
- [MCP](/docs/mcp)
- [Adding users](/docs/invitations)
