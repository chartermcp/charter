The conventional name is `charter.toml`. Charter reads it, applies it to the database, and serves MCP, REST, OpenAPI, and docs from that definition. Keys are camelCase.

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
name = "api_key"
type = "string"
sensitive = true

[[fields]]
name = "author_id"
type = "relation"
relations = { resource = "auth_users", type = "many-to-one", name = "author" }

[[permissions]]
resourceName = "posts"
role = "user"
action = "read"
fields = ["id", "title", "author_id"]
```

Preview a live diff without writing anything:

```sh
charter config:import --path ./charter.toml
```

Apply the upsert:

```sh
charter config:import --path ./charter.toml --apply
```

> [!INFO]
> Whole-registry import and export are CLI only. `config:import` still previews unless `--apply` is passed. `--prune` also needs `--yes`.

## Sections

| Section | What it holds |
| --- | --- |
| `[[resources]]` | Named collections of records, plus the field bindings for each resource |
| `[[fields]]` | Reusable field definitions |
| `[[permissions]]` | Per role, resource, and action: fields, row filters, and write checks |
| `[[webhooks]]` | Outbound webhook endpoints. Header values and secrets are environment variable names |

Roles are not a section of their own. Import creates a role name when a permission row first mentions it.

Resource flags include `readOnly` and `allowAnonymousAccess`. Binding flags include `unique`, `defaultValue`, `validations`, `generatedFrom`, `section`, and `position`. A field may set `sensitive = true` on any type except `relation`. Stored values are encrypted. Unique, searchable, sortable, and `generatedFrom` are refused on a sensitive field. Permission filters and checks cannot name one. A relation may target another resource or `auth_users`. Unknown keys are refused.

## Import and export

Rows present in the database but missing from the file stay put unless you also pass `--prune --yes`. After a prune that deletes resources, restart `charter serve` so routes match.

```sh
charter config:export
```

`charter config:export` refuses to replace a file that already exists. `--path`, `CHARTER_CONFIG_PATH`, and `CHARTER_EXPORT_PATH` override the default `charter.toml`. YAML paths are refused.

## Next steps

- [Resources](/docs/resources)
- [Roles and permissions](/docs/roles-and-permissions)
