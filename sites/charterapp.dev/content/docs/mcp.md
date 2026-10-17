---
eyebrow: Connect
title: MCP
lead: Agents shape the schema and read your data over MCP, checked against the same permission rules as REST.
description: Charter's MCP interface.
next_href: /docs/rest-api/
next_title: REST API
---

## Transports

`charter mcp` serves MCP over stdio, for a client that launches Charter as a child process: Claude Code, Codex, Gemini CLI or Claude Desktop. It applies the database schema on startup and runs a job worker alongside the session. `charter serve` and `charter dev` serve the same tools over HTTP at `/mcp`.

## Register a client

```sh
claude mcp add acme-api -- charter mcp
codex mcp add acme-api -- charter mcp
gemini mcp add -s project acme-api -- charter mcp
```

For Claude Desktop, add Charter to `mcpServers`:

```json
{
  "mcpServers": {
    "acme-api": {
      "command": "charter",
      "args": ["mcp"]
    }
  }
}
```

## Roles

MCP tool calls carry no per-user identity, so the server acts as one role, set with `CHARTER_MCP_ROLE`. `charter setup` writes `CHARTER_MCP_ROLE=user`. Reads are checked against that role's permissions.

> [!WARNING]
> A permission that filters rows by a claim of the caller, such as "rows you own", matches nothing over MCP.

## Tools

- Records: `get_record`, `list_records` (filtering, sorting and paging)
- Resources: `create_resource`, `update_resource`, `delete_resource`
- Fields: `create_field`, `update_field`, `delete_field`, `list_resource_fields`, `attach_field`, `update_resource_field`, `detach_field`
- Permissions: `grant_permission`, `update_permission`, `delete_permission`
- Webhooks: `list_webhooks`, `get_webhook`, `create_webhook`, `delete_webhook`
- Users: `list_users`, `get_user`

> [!DANGER]
> Destructive tools such as `delete_resource` drop data for good. They are marked that way for clients that ask for confirmation.

## Compared with the CLI

The CLI covers the same schema operations and more of account management. It can update webhooks and create, update or disable users, which MCP can't do yet. MCP can read records, which the CLI can't. From the command line, use REST for records.
