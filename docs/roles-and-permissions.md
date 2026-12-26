A role is a name on a user, such as `user`, `editor`, or `admin`. Assign roles with `charter roles:assign`. Create them with `charter roles:create`.

```toml
[[permissions]]
resourceName = "posts"
role = "user"
action = "create"
fields = ["title", "body", "author_id"]
checks = [{ field = "author_id", operator = "eq", claim = "id" }]

[[permissions]]
resourceName = "posts"
role = "user"
action = "update"
fields = ["title", "body"]
filters = [{ field = "author_id", operator = "eq", claim = "id" }]
```

## Admin role

Holders of `CHARTER_ADMIN_ROLE` (default `admin`) get registry tools over `/mcp`. That role does not grant record access by itself. Grant permissions to the admin role like any other role.

## Three layers

| Layer | When it applies | What it does |
| --- | --- | --- |
| `fields` | create, read, update | Which attributes the role may see or write. `*` grants every field |
| `filters` | read, update, delete | Row-level WHERE clauses |
| `checks` | create, update | Values Charter injects or enforces on write |

The same permission rows gate REST `/v1`, MCP record tools, and Assistant record lookups. Read field lists do not hide `id`, `created_at`, or `updated_at`. Those system columns stay on every record. A role that can read a sensitive field still sees `"••••••••"` unless the request reveals it. Filters and checks cannot name a sensitive field. See [Assistant](/docs/assistant).

## Filters

Enforced operators: `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `nin`, `is_null`, `is_not_null`, and `_or`. Anything outside this allow-list fails closed.

Each atom names a `field` and an `operator`, plus either a literal `value` or a `claim`. The claim Charter resolves is `id`, the caller's user id.

`in` and `nin` may use `refTable` instead of a value list. That object names `table`, `field`, and `claimField`, so a role can match membership in a related table.

An `_or` group holds a `filters` array. Nested `_or` groups are refused.

## Checks

Enforced operators: `eq` and `in`. An `eq` check with `claim` or `value` makes that field optional on create or update and stamps the value.

> [!INFO]
> Claim-scoped filters, such as rows you own, work over HTTP MCP because every call carries the token's user id.

## Anonymous access

Set `allowAnonymousAccess` on a resource to accept unauthenticated reads. Those callers hold the `public` role when that role exists. Writes still need a token.

## Authenticating requests

Pass a Bearer access token on every `/v1` call:

```sh
curl http://127.0.0.1:8000/v1/posts \
  -H "Authorization: Bearer $CHARTER_TOKEN"
```

Issue a token with `charter tokens:create`, `POST /api/auth/token`, or, after a web login, `POST /api/auth/token/session`. Sign-up and SSO are on [Adding users](/docs/invitations) and [SSO](/docs/sso).

## Next steps

- [Assistant](/docs/assistant)
- [Adding users](/docs/invitations)
- [SSO](/docs/sso)
- [REST API](/docs/rest-api)
