# webhooks

The webhooks bounded context, as one self-contained crate: domain types, the
Postgres schema, the admin CRUD HTTP API, and the queue delivery job.

## What it exposes

- **Types** (`types.rs`) — `WebhookRow`, `CreateWebhook`, `UpdateWebhook`.
- **Schema** (`schema.rs`) — `SCHEMA` / `INDEX` / `STATEMENTS` / `DROP_STATEMENTS`
  as plain `&str` consts. The crate never opens a connection; the composition
  root applies them:
  ```rust
  db::ensure_schema(&pool, &[webhooks::STATEMENTS]).await?;
  ```
- **Repository** (`repository.rs`) — `Webhooks::new(pool)` with `list`/`get`/
  `create`/`update`/`delete`.
- **Handlers** (`handlers.rs`) — mount with `webhooks::routes()`, which merges
  under `/v1/metadata` (the parent router supplies the auth/setup guards):
  `GET|POST /webhooks`, `GET|PATCH|DELETE /webhooks/{id}`.
- **Job** (`job.rs`) — `WebhookDeliveryJob` (`queue::Job`): loads the webhook,
  POSTs the event, signs the body with HMAC-SHA256 when a `secret` is set, and
  returns `Err` on failure so the queue retries with backoff.

## Dependencies

Infrastructure only: `db` (`Pool`/`Error`), `queue` (`Job`), `validation`
(JSON:API + `Valid`), `axum`, plus `reqwest`/`hmac`/`sha2` for delivery. It
does **not** depend on `metadata`. Because `webhooks → queue → db`, `db` cannot
own the schema (cycle) — hence the `const` DDL applied by the caller.

## Not wired up yet

Nothing dispatches `WebhookDeliveryJob` — there is no event bus. The job is
defined and registered (`src/jobs.rs`) so it runs the moment something enqueues
it. The YAML config-as-code path for webhooks still lives in the `config` crate.
