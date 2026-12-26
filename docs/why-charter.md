Operators shape the API, and end-user agents call the resources you define.

## The problem

Most API tools make you write the same thing several times. A new resource means a database model, validation, a route for each operation, a response shape, and permission rules, usually copied from the last resource and edited by hand. When a field changes, every copy has to change with it.

Agents now call APIs too. An agent can use the API when the API lists its resources, fields, and permissions.

## MCP to build, MCP to serve

Charter exposes Model Context Protocol (MCP) for two jobs. Admin MCP is for operators. Resource MCP is the automatic server for those resources, under the same roles as REST.

```mcp-cards
```

## Apply a config file

You may describe resources, fields, validation, and permissions in one `charter.toml`. Put that file in version control if you want, or skip the file and change the API from the CLI or MCP. `charter config:export` writes the live definition. `charter config:import` reads it, and an import without `--apply` lists what would change.

## Roles and permissions

A permission gives one role one action on one resource. It lists the fields that role may read or write, and it can limit rows to the caller. REST and MCP both check that permission on every request.

## The same records

MCP, REST, and the CLI act on the same resources. A record an agent creates over MCP shows up in the next API response and in the CLI.

The same definition fills in the reference docs at `/docs` and one OpenAPI 3.1 document at `/openapi.json`. They update when resources or fields change.

The same `charter` binary runs local development and production. Deploy that runtime, then apply the config. Production runs `charter serve`. The schema is not baked into the image.

## Next steps

- [Install](/docs/install)
- [Quickstart](/docs/quickstart)
