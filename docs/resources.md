A resource is a named collection of records. You define its fields once in the [config file](/docs/config-file). Charter then serves the same records over REST, MCP, and the CLI, with validation and permissions on every request.

```toml
[[resources]]
name = "posts"
description = "Blog posts"
enabled = true
fields = [
  { field = "title", required = true, sortable = true, searchable = true },
  { field = "author_id", required = true },
]
```

Import that file with `charter config:import --apply`, or change the registry with `charter resources:*` and `charter fields:*`.

## What you get

- REST endpoints at `/v1/{resource}`
- Validation against the field definitions on every write
- Role-based permissions on every read and write
- An entry in the generated OpenAPI document
- Ledger entries for registry changes such as resources, fields, roles, permissions, users, and tokens

## Naming and flags

Resource, field, and role names must start with a letter, use only letters, digits, and underscores, and stay within 100 characters. Names that start with `_` are reserved. `users` and `auth_users` cannot be resource names. `auth_users` is the built-in relation target for signed-up accounts.

| Flag | Default | Effect |
| --- | --- | --- |
| `enabled` | `true` | When false, routes stay offline without deleting the definition or data |
| `readOnly` | `false` | Blocks all writes |
| `allowAnonymousAccess` | `false` | Unauthenticated reads use the `public` role when that role exists |
| `description` | none | Optional text |

## System columns

Every resource table includes `id`, `created_at`, `updated_at`, and `deleted_at`. Soft delete is always on. A later retrieve for a deleted id looks like a missing row.

Reads always return `id` on the record and `created_at` and `updated_at` in `attributes`. A role's read field list does not hide those columns. `fields=` may name them; see [REST API](/docs/rest-api).

## Field types

| Type | Use for |
| --- | --- |
| `string` | Short text |
| `text` | Long-form text |
| `number` | Integers or floating-point values |
| `boolean` | True or false |
| `datetime` | ISO 8601 date-time |
| `timestamp` | Numeric timestamp |
| `uuid` | UUID strings |
| `json` | Arbitrary JSON |
| `enum` | One of a fixed set of strings |
| `relation` | Foreign key to another resource or `auth_users` |

A binding may set `required`, `sortable`, `searchable`, `unique`, `defaultValue`, and `validations`. Mark a field unique when live rows must not share that value.

Any type except `relation` may set `sensitive = true`. Charter encrypts the stored value with `APP_KEY`. Default reads return `"••••••••"` when a value is stored, or `null` when it is empty. Unique, searchable, sortable, and `generatedFrom` are refused on a sensitive field. See [REST API](/docs/rest-api) for reveal.

## Relations

| Type | Meaning |
| --- | --- |
| `many-to-one` | Many records point at one target |
| `one-to-one` | One record points at one target |
| `one-to-many` | One parent has many children |
| `many-to-many` | Either side links to many on the other |

`relations` holds `resource`, `type`, optional `name`, and optional `onDelete`. `onDelete` may be `cascade`, `restrict`, or `none`. Charter stores that value on the relation. A record `DELETE` soft-deletes that one row.

## Next steps

- [Roles and permissions](/docs/roles-and-permissions)
- [REST API](/docs/rest-api)
