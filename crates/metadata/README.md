# `metadata`

REST endpoints for managing the Snaapi registry — resources, fields,
permissions, and webhooks. Reads and writes the `sn_resources`, `sn_fields`,
`sn_permissions`, and `sn_webhooks` tables managed by the [`config`] crate.

All responses follow the [JSON:API 1.1](https://jsonapi.org/format/) spec
(`Content-Type: application/vnd.api+json`). All POST/PATCH endpoints validate
the request body through the [`validation`] crate: unknown fields are dropped
silently, missing required fields and business-rule violations are returned as
a JSON:API error document.

[`config`]: ../config
[`validation`]: ../validation

## Mounting

```rust
let pool = db::connect_from_env().await?;
let app = axum::Router::new()
    .nest("/v1/metadata", metadata::router(pool));
```

In this repository it is mounted automatically by `nido serve` at
`/v1/metadata`.

## Endpoints

Resources, fields, permissions, and webhooks each follow the same shape:

| Method   | Path                      | Description                              |
|----------|---------------------------|------------------------------------------|
| `GET`    | `/{collection}`           | List rows (supports filter query params) |
| `POST`   | `/{collection}`           | Create a new row (validated)             |
| `GET`    | `/{collection}/{id}`      | Fetch one row by `id` (UUID)             |
| `PATCH`  | `/{collection}/{id}`      | Update only the keys in the body         |
| `DELETE` | `/{collection}/{id}`      | Delete by `id`                           |

Where `{collection}` is one of `resources`, `fields`, `permissions`, `webhooks`.
Each collection also doubles as the JSON:API `type` value in responses.

### List filters

- `GET /fields?resource_id=<uuid>` — fields for a single resource.
- `GET /permissions?resource_id=<uuid>&role=<role>` — either or both filters.

### Status codes

| Code | When                                              |
|------|---------------------------------------------------|
| 200  | `GET`, `PATCH` — body is a JSON:API document      |
| 201  | `POST` — body is the created resource document    |
| 204  | `DELETE` — empty body                             |
| 400  | Malformed JSON, invalid UUID, FK references missing |
| 404  | Row not found                                     |
| 409  | Unique constraint violation                        |
| 415  | Wrong `Content-Type`                              |
| 422  | Body parsed but failed a `Validate` rule          |
| 500  | Unhandled database/serialization error            |

## JSON:API response shape

### Single resource (`GET /resources/{id}`, `POST`, `PATCH`)

```json
{
  "data": {
    "type": "resources",
    "id": "8c3e2f1a-…-…",
    "attributes": {
      "name": "posts",
      "description": "Blog posts",
      "enabled": true,
      "read_only": false,
      "enable_soft_delete": false,
      "allow_anonymous_access": false,
      "created_at": "2026-05-22T12:00:00Z",
      "updated_at": "2026-05-22T12:00:00Z"
    }
  }
}
```

### Collection (`GET /resources`)

```json
{
  "data": [
    { "type": "resources", "id": "…", "attributes": { … } },
    { "type": "resources", "id": "…", "attributes": { … } }
  ]
}
```

### Relationships

Fields and permissions belong to a resource; the parent appears as a
`relationships.resource` linkage object:

```json
{
  "data": {
    "type": "fields",
    "id": "…",
    "attributes": { "name": "title", "type": "string", "required": true, … },
    "relationships": {
      "resource": {
        "data": { "type": "resources", "id": "8c3e2f1a-…-…" }
      }
    }
  }
}
```

### Errors

Every 4xx/5xx response uses the JSON:API error document:

```json
HTTP/1.1 422 Unprocessable Entity
Content-Type: application/vnd.api+json

{
  "errors": [
    {
      "status": "422",
      "code": "invalid_identifier",
      "title": "Validation Error",
      "detail": "must start with a letter or underscore",
      "source": { "pointer": "/data/attributes/name" }
    },
    {
      "status": "422",
      "code": "invalid_value",
      "title": "Validation Error",
      "detail": "must be one of: string, number, boolean, datetime, timestamp, json, uuid, text, enum, relation",
      "source": { "pointer": "/data/attributes/type" }
    }
  ]
}
```

Non-validation errors (404, 409, 500, …) emit a single error object without a
`source`:

```json
{
  "errors": [
    { "status": "404", "code": "not_found", "title": "Not Found", "detail": "resource not found" }
  ]
}
```

## Request bodies

Request bodies are plain JSON (not wrapped in `data.attributes`) — this keeps
client code lightweight while every response still conforms to JSON:API. The
extractor accepts `Content-Type: application/json` and
`application/vnd.api+json`.

## Examples

```bash
# Create a resource.
curl -X POST http://localhost:3000/v1/metadata/resources \
  -H 'Content-Type: application/json' \
  -d '{"name": "posts", "description": "Blog posts"}'

# Add a field — unknown keys (like `extra`) are dropped before validation.
curl -X POST http://localhost:3000/v1/metadata/fields \
  -H 'Content-Type: application/json' \
  -d '{
        "resource_id": "<uuid-from-resource-response>",
        "name": "title",
        "type": "string",
        "required": true,
        "extra": "ignored"
      }'

# Permission with checks.
curl -X POST http://localhost:3000/v1/metadata/permissions \
  -H 'Content-Type: application/json' \
  -d '{
        "resource_id": "<uuid>",
        "role": "user",
        "action": "create",
        "fields": ["title", "status"],
        "checks": [{"field": "author_id", "operator": "eq", "claim": "id"}]
      }'

# Webhook.
curl -X POST http://localhost:3000/v1/metadata/webhooks \
  -H 'Content-Type: application/json' \
  -d '{
        "name": "posts-to-slack",
        "url": "https://hooks.example.com/snaapi/posts",
        "event_pattern": "posts.*",
        "retry_config": {
          "max_attempts": 5,
          "backoff_multiplier": 2.0,
          "initial_delay_ms": 1000,
          "max_delay_ms": 300000
        }
      }'
```

## PATCH semantics

Only keys present in the body are applied. To clear a nullable field
explicitly, pass `null`:

```json
{ "description": null }
```

Omitted keys are left unchanged.

## Validation rules summary

| Field                                | Rule                                          |
|--------------------------------------|-----------------------------------------------|
| Resource/field/permission `name`     | Required, ≤ 63 chars, Postgres identifier     |
| Resource/field `description`         | ≤ 4096 chars                                  |
| Field `type`                         | One of the 10 field types                     |
| Field `enum_values` (when `type=enum`) | Non-empty array of non-empty strings        |
| Field `relations` (when `type=relation`) | Object with `resource`, `field`, `type`   |
| Permission `action`                  | One of `create`, `read`, `update`, `delete`   |
| Permission `role`                    | Required, ≤ 63 chars                          |
| Webhook `name`                       | Required, ≤ 63 chars                          |
| Webhook `url`                        | Required, ≤ 2048 chars, `http(s)://…`         |
| Webhook `event_pattern`              | Required, ≤ 255 chars                         |
| Webhook `retry_config.max_attempts`  | 1–50                                          |
| Webhook `retry_config.backoff_multiplier` | 1.0–10.0                                 |
| Webhook `retry_config.initial_delay_ms` | ≥ 1                                        |
| Webhook `retry_config.max_delay_ms`  | ≥ `initial_delay_ms`                          |
