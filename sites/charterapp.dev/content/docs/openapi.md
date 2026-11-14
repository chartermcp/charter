---
eyebrow: Connect
title: OpenAPI
lead: An OpenAPI document generated from your config so the spec matches the API.
description: Where Charter serves OpenAPI 3.1 and how to include registry paths.
next_href: /docs/realtime/
next_title: Realtime
---

Charter builds one OpenAPI 3.1.0 document from the live registry. When you change resources or fields, the next request to the spec endpoints sees the update. There is no separate per-resource spec URL.

## Endpoints

| Path | Format |
| --- | --- |
| `/openapi.json` | JSON |
| `/openapi.yaml` | YAML |

Both describe the enabled `/v1/...` resource paths, auth, `POST /v1/mcp` (Resource MCP), `POST /mcp` (Admin MCP), and the other HTTP routes that ship with the binary.

Add registry (operator) paths with a query flag. The caller must present an admin credential:

```
/openapi.json?registry=true
```

## Disable

Turn the endpoints off with `--no-openapi` or `CHARTER_DISABLE_OPENAPI`. See [Environment variables](/docs/environment-variables/) and the [CLI](/docs/cli/) reference.

## Using the spec

Import `/openapi.json` into Postman, Insomnia, Redoc, Swagger UI or any OpenAPI 3.1 client. Relation fields may carry an `x-charter-relation` extension with the target resource, cardinality, and optional include alias. Many-to-one and one-to-one properties are a UUID string. One-to-many and many-to-many properties are an array of UUID strings.

Human-readable try-it docs for the same registry live at `/docs` on the running server (separate from this marketing site). Agents can also read `/llms.txt`.
