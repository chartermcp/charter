# kernel

Shared types, validators, and access-token claims. Persistence, the registry,
jobs, the ledger, and the `/v1` records service live in `database`. CSV parse
and preview live in `charter-csv`. `kernel` does not open a database and does
not read the environment.

Domain-driven design applies to this meta-model (resources, fields, bindings,
permissions), not to customer jsonb records. See
[docs/architecture.md](../../docs/architecture.md).

## Modules

| Module | Responsibility |
| --- | --- |
| `types` | Wire DTOs and value objects for registry mutations (`FieldType`, `Action`, ids) |
| `validation` | Shared validators, JSON:API error shapes, and field-value checks |
| `access_token` | PASETO v4.local access-token claims |

Higher crates (`database`, `charter-http`, `cli`, `mcp`, `docs`) depend on
`kernel`. `kernel` depends on no other workspace crate.
