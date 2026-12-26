There are no webhook CLI commands and no delivery jobs.

## Config file

A `[[webhooks]]` section in `charter.toml` is accepted and ignored on import.

## Watch changes

Watch registry changes with the ledger:

```sh
charter ledger:list --follow
```

Record reads stay on REST `/v1` and MCP record tools. See [REST API](/docs/rest-api) and [MCP](/docs/mcp).

## Next steps

- [REST API](/docs/rest-api)
- [MCP](/docs/mcp)
- [CLI](/docs/cli)
