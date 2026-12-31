Charter serves a JSON:API-shaped REST API for every enabled resource. The same [permissions](/docs/roles-and-permissions) that gate MCP apply here.

```sh
curl http://127.0.0.1:8000/v1/posts \
  -H "Authorization: Bearer $CHARTER_TOKEN"
```

Prefer `Content-Type: application/vnd.api+json` for document bodies.

## Paths

| Method | Path | Action |
| --- | --- | --- |
| `GET` | `/v1/{resource}` | List |
| `POST` | `/v1/{resource}` | Create |
| `GET` | `/v1/{resource}/{id}` | Retrieve |
| `PUT` | `/v1/{resource}/{id}` | Replace |
| `PATCH` | `/v1/{resource}/{id}` | Partial update |
| `DELETE` | `/v1/{resource}/{id}` | Soft delete |

`PUT` requires every writable required field. `PATCH` leaves omitted fields as they are.

## Create example

```sh
curl -X POST http://127.0.0.1:8000/v1/posts \
  -H "Content-Type: application/vnd.api+json" \
  -H "Authorization: Bearer $CHARTER_TOKEN" \
  -d '{
    "data": {
      "type": "posts",
      "attributes": {
        "title": "New listing",
        "body": "Details here"
      }
    }
  }'
```

A successful read returns `data`. A list also returns `meta`. Relation values live in `attributes`. Every record includes `id`, plus `created_at` and `updated_at` in `attributes`. Those system columns stay present even when a role's read fields omit them.

## List query

List filters use `field__operator=value`. Operators are `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `nin`, `is_null`, `is_not_null`, `like`, `ilike`, `contains`, `starts_with`, and `ends_with`. Pattern operators need a searchable text field. A list accepts at most 20 filters.

```sh
curl "http://127.0.0.1:8000/v1/posts?status__eq=published&title__contains=hello" \
  -H "Authorization: Bearer $CHARTER_TOKEN"
```

`_sort` names one sortable field, `id`, `created_at`, or `updated_at`. Prefix with `-` for descending. `_limit` defaults to 100 and maxes at 1000. `_offset` defaults to 0 and maxes at 100000. `fields` is a comma-separated projection of readable fields. It may also name `id`, `created_at`, or `updated_at`. `id` is the JSON:API record id, not an attribute. Naming only those system columns returns the record with no custom attributes. Custom attributes still follow the `fields` list. Unknown or unreadable custom fields are refused. `include` is refused.

## Sensitive fields

A field with `sensitive = true` is stored encrypted. Default reads return `"••••••••"` when a value is stored, or `null` when it is empty. Reveal with `?reveal=true`, `?reveal_sensitive=true`, or `X-Reveal-Secrets: true` when the caller can read the field and `CHARTER_REVEAL_SECRETS=true`. When that variable is false or unset, reveal is ignored.

Filters other than `is_null` and `is_not_null`, and `_sort`, are refused on a sensitive field. Writes send the original type. Writing `"••••••••"` is refused. `PATCH` that omits the field leaves the stored value as it is.

## Soft delete

`DELETE` sets `deleted_at` on that record. Later `GET` for that id returns not found.

## Auth

Issue a token with `charter tokens:create`. Password mode also accepts `POST /api/auth/token`. After a web login, `POST /api/auth/token/session` issues a Bearer token. A resource with `allowAnonymousAccess` accepts unauthenticated reads under the `public` role. See [Roles and permissions](/docs/roles-and-permissions).

A missing, invalid, expired, or revoked token gets `401` with `WWW-Authenticate: Bearer`. Token issue, signup, and password change are limited to 10 requests per minute. A caller over that limit gets `429` with code `too_many_requests`.

## Record events

Writes append a ledger entry in the same transaction as the record. `record.updated` includes the written `attributes` and a `changes` map of `{old, new}` for each field that changed. Sensitive fields and secret-looking names are `[redacted]`. Quantity names such as `max_tokens` stay visible. Webhook consumers receive that same payload.

## Next steps

- [Roles and permissions](/docs/roles-and-permissions)
- [MCP](/docs/mcp)
- [Errors](/docs/errors)
