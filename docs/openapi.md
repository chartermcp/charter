When you change resources or fields, the next request to the spec endpoints sees the update.

```sh
curl -sS http://127.0.0.1:8000/openapi.json | head
```

You may import that URL into Postman, Insomnia, Redoc, Swagger UI, or any OpenAPI 3.1 client.

## Endpoints

| Path | Format |
| --- | --- |
| `/openapi.json` | JSON |
| `/openapi.yaml` | YAML |
| `/.well-known/api-catalog` | Linkset pointing at the spec |

Both spec paths describe the enabled `/v1/...` resource paths and the auth endpoints under `/api`. HTTP MCP at `/mcp` is not in the spec.

A sensitive field is marked in the spec. Default reads document `"••••••••"`. The response schema is the mask, the original type, or `null`. Writes keep the original type. List and retrieve operations document `reveal`, `reveal_sensitive`, `X-Reveal-Secrets`, and `CHARTER_REVEAL_SECRETS`.

## Disable

Turn the spec and catalog off with `CHARTER_DISABLE_OPENAPI=true`. See [Environment variables](/docs/environment-variables).

## Using the spec

Human-readable try-it docs for the same registry live at `/docs` on the running Charter server. That runtime `/docs` is separate from this marketing site. Hide it with `CHARTER_DISABLE_DOCS=true`.

## Next steps

- [REST API](/docs/rest-api)
- [Resources](/docs/resources)
- [Environment variables](/docs/environment-variables)
