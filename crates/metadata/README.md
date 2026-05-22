# `metadata`

REST endpoints for managing the Snaapi registry — resources, fields,
permissions, and webhooks. Reads and writes the `sn_resources`, `sn_fields`,
`sn_permissions`, and `sn_webhooks` tables managed by the [`config`] crate.

All POST/PATCH endpoints validate the request body through the [`validation`]
crate: unknown fields are dropped silently, missing required fields and
business-rule violations are returned as a structured JSON error.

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

### List filters

- `GET /fields?resource_id=<uuid>` — fields for a single resource.
- `GET /permissions?resource_id=<uuid>&role=<role>` — either or both filters.

### Status codes

| Code | When                                              |
|------|---------------------------------------------------|
| 200  | `GET`, `PATCH`                                    |
| 201  | `POST` (response body is the created row)         |
| 204  | `DELETE`                                          |
| 400  | Malformed JSON, invalid UUID, FK references missing |
| 404  | Row not found                                     |
| 409  | Unique constraint violation (duplicate `name`, etc.) |
| 415  | Wrong `Content-Type`                              |
| 422  | Body parsed but failed a `Validate` rule          |
| 500  | Unhandled database/serialization error            |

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
          "maxAttempts": 5,
          "backoffMultiplier": 2.0,
          "initialDelayMs": 1000,
          "maxDelayMs": 300000
        }
      }'
```

### Validation failure shape

```json
HTTP/1.1 422 Unprocessable Entity
{
  "error": "validation_failed",
  "message": "Request body failed validation",
  "errors": [
    { "field": "name", "code": "invalid_identifier",
      "message": "must start with a letter or underscore" },
    { "field": "type", "code": "invalid_value",
      "message": "must be one of: string, number, boolean, datetime, timestamp, json, uuid, text, enum, relation" }
  ]
}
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
