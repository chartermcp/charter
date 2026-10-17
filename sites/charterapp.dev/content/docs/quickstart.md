---
eyebrow: Get started
title: Quickstart
lead: Set up a project, run Charter locally and connect an agent.
description: Get started with Charter.
next_href: /docs/config-file/
next_title: Config file
---

## Set up a project

`charter setup` writes a `.env` (SQLite database, signing key, MCP role), a `.gitignore` and an optional `compose.yaml` for Postgres later. It is safe to re-run. It skips any file that already exists unless you pass `--force`.

```sh
mkdir acme-api && cd acme-api
charter setup --yes
```

If it finds Claude Code, Codex or Gemini CLI on your `PATH`, it prints the command that registers Charter with that agent.

## Run it

```sh
charter dev
```

```text
  Charter v1.0.0-alpha.1 (dev)
    ✓ REST      http://localhost:3000/v1
    ✓ OpenAPI   http://localhost:3000/openapi.json
    ✓ Docs      http://localhost:3000/docs
    ✓ LLMs      http://localhost:3000/llms.txt
    ✓ MCP       http://localhost:3000/mcp
    ✓ Worker    queues: default, imports, webhooks
```

> [!INFO]
> On the first run it also seeds a control-plane admin, `dev@local.host`, and prints its password and API key once. Pass `--reseed` to rotate them.

## Load a config

Describe your resources, fields and permissions in a YAML or TOML file, then import it. Without `--apply` the import is a dry run that only reports what would change.

```sh
charter import config --path charter.toml
charter import config --path charter.toml --apply
```

## Make a request

Use the API key `charter dev` printed. Records are served as JSON:API under `/v1/{resource}`, and the key's role needs a `read` permission on the resource.

```sh
curl -H "authorization: Bearer $CHARTER_KEY" http://localhost:3000/v1/properties
```

## Connect an agent

`charter mcp` runs the MCP server over stdio for a client that launches it. Register it with your agent:

```sh
claude mcp add acme-api -- charter mcp
codex mcp add acme-api -- charter mcp
gemini mcp add -s project acme-api -- charter mcp
```

Then ask the agent to design your API. The MCP page lists the tools it gets.
