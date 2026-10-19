---
eyebrow: Define
title: Config file
lead: One file describes resources, fields, relations, roles and permissions.
description: The Charter config file. Import and export resources, fields, permissions and webhooks as TOML or YAML.
next_href: /docs/resources/
next_title: Resources
---

The config file is the only copy of your API definition. Charter reads it, applies it to the database, and serves Model Context Protocol (MCP), Representational State Transfer (REST), OpenAPI and docs from that definition. There is no schema version field. The conventional name is `charter.toml`. YAML works too when the path ends in `.yaml` or `.yml`.

> [!INFO]
> Whole-registry import and export are CLI only. The HTTP registry at `/registry/...` is per-entity create, read, update and delete for operators.

## Sections

Four top-level arrays. Roles are not a section of their own. Import creates a role name when a permission row first mentions it.

| Section | What it holds |
| --- | --- |
| `[[resources]]` | Named collections of records, plus the field bindings for each resource |
| `[[fields]]` | Reusable field definitions (name, type, display metadata) |
| `[[permissions]]` | Per role, resource and action: which fields, row filters and write checks apply |
| `[[webhooks]]` | Optional outbound HTTP callbacks on record changes |

Keys in the file use camelCase (`resourceName`, `allowAnonymousAccess`, `defaultValue`, `eventPattern`, `retryConfig`).

## Formats

`charter import config` picks the parser from the file extension:

- `.toml` → TOML
- anything else (including `.yaml` / `.yml`) → YAML

`charter export` writes TOML by default. Pass `--format yaml`, or set `CHARTER_EXPORT_FORMAT=yaml`, for YAML. An existing export path is never overwritten; the command fails instead.

TOML has no `null`. Omit optional keys rather than writing null. Floats such as `backoffMultiplier` must be written `2.0`, not `2`.

## Import and export

Preview a live diff against the database (writes nothing):

```sh
charter import config --path examples/config.toml
```

Apply the upsert:

```sh
charter import config --path examples/config.toml --apply
```

Rows present in the database but missing from the file stay put unless you also pass `--prune --yes`. That combination deletes those live rows. Without `--apply`, nothing is written.

Export the running definition:

```sh
charter export --path ./charter.toml
charter export --path ./charter.yaml --format yaml
```

You can set `CHARTER_CONFIG_PATH` or `CHARTER_EXPORT_PATH` instead of `--path`. See the [CLI](/docs/cli/) reference for every flag.

## Example

A minimal TOML shape (see `examples/config.toml` in the release for a fuller sample):

```toml
[[resources]]
name = "posts"
description = "Blog posts"
enabled = true
fields = [
  { field = "title", required = true, sortable = true, searchable = true },
  { field = "author_id", required = true },
]

[[fields]]
name = "title"
type = "string"
displayName = "Title"

[[fields]]
name = "author_id"
type = "relation"
relations = { resource = "users", field = "id", type = "many-to-one", name = "author" }

[[permissions]]
resourceName = "posts"
role = "user"
action = "read"
fields = ["id", "title", "author_id"]
```

Next, see [Resources](/docs/resources/) for field types and bindings, and [Roles and permissions](/docs/roles-and-permissions/) for the three-layer permission model.
