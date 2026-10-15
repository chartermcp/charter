# Architecture

Charter is a schema-driven API runtime. The product domain is a *meta-model*
(resources, fields, bindings, permissions, webhooks) that defines *other*
domains at runtime. Customer entities on `/v1` are jsonb records shaped by the
registry — not typed Rust aggregates.

Domain-driven design therefore applies to **Charter’s own product language**,
not to each tenant’s `posts` / `homes` tables. Anemic services over jsonb
records are intentional for the data-plane interpreter; richness belongs in the
registry and authorization rules.

## Planes

The HTTP surface is organized into three planes (see also
[integration-tests.md](integration-tests.md)):

| Plane | Paths | Responsibility |
| --- | --- | --- |
| **Control** | `/registry/*` | Schema mutations: resources, fields, bindings, permissions, webhooks |
| **Data** | `/v1/*` | CRUD over registry-defined records under role/field/row scope |
| **Auth** | `/api/auth/*` | Users, sessions, API keys, OAuth, access tokens |

Adapters that are not HTTP — CLI, MCP, config import, console — call the same
kernel services so validation and persistence cannot drift by door.

## Bounded contexts

These are conceptual ownership boundaries inside the modular monolith. They are
not separate crates yet; module edges should respect them before any crate
split.

| Context | Owns | Lives today |
| --- | --- | --- |
| **Registry** | Resource aggregate (resource + field bindings + permissions), field catalog, schema validation | `kernel::registry`, `kernel::types`, registry rows in `kernel::db` |
| **Records** | Interpreting schemas against jsonb records: validate, write, query, sideload | `kernel::v1` (`ResourceService`, actor, context) |
| **Identity** | Users, sessions, API keys, password/OAuth flows, principal → actor mapping | Persistence in `kernel::db::auth`; application logic in `server::services::auth` / `server::handlers::auth` |
| **Delivery** | Webhook subscriptions, job queue, retry policy, delivery workers | `kernel::jobs`, webhook metadata; workers in `server::jobs` |
| **Audit** | Append-only ledger of mutations | `kernel::ledger` |
| **Observability** | Traces, metrics, logs | `otel` crate |

### Aggregate note (Registry)

The primary aggregate root is a **Resource** together with its per-resource
**field bindings** and **permissions**. Field *definitions* are a shared
catalog (reusable across resources), not owned children of one resource.
`ResourceWithRelations` is the aggregate read model loaded for authorization
and control-plane views.

### Identity seam

Kernel data-plane code speaks only [`Actor`](../crates/kernel/src/v1/actor.rs)
(and `registry::authz::Claims`). The server resolves HTTP credentials into a
`Principal`, then maps that to `Actor` in middleware before records handlers
run. Do not pull `Principal` into `kernel`.

| Layer | Location |
| --- | --- |
| Persistence | `crates/kernel/src/db/auth/` (`Users`, `Sessions`, `ApiKeys`, …) |
| Application | `crates/server/src/services/auth/` |
| HTTP | `crates/server/src/handlers/auth/` (`Principal`, sign-in/up, tokens) |
| Edge mapping | `crates/server/src/middleware/resource_context.rs` → `Actor` |

Physical crate extraction waits until this seam is stable; document first,
move later.

### Delivery HTTP boundary

Domain services stay in `kernel`; axum routers live in `server`:

| Surface | Domain | HTTP |
| --- | --- | --- |
| Records `/v1` | `kernel::v1::ResourceService`, `LifecycleEvent` | `server::handlers::records` |
| Ledger read | `kernel::ledger::Ledger` | `server::handlers::ledger` |
| Registry `/registry` | `kernel::registry::*`, `RegistryAction` | `server::handlers::metadata` |

Webhook fan-out takes [`LifecycleEvent`](../crates/kernel/src/v1/lifecycle.rs);
registry mutations append ledger rows via
[`RegistryAction`](../crates/kernel/src/registry/audit.rs).

### Delivery adapters

HTTP (`server`), CLI (`cli`), MCP (`mcp_server`), and the console UI
(`console` via `ConsoleHost`) are delivery adapters. OpenAPI/docs consume
registry read models; they must not own schema rules.

## Ports

Cross-cutting ports keep infrastructure swappable:

- `kernel::db::Database` — DML for Postgres and SQLite
- `kernel::ledger::Ledger` — audit append/read
- `kernel::jobs::Queue` — background work
- `kernel::v1::WebhookDispatch` — fan-out after record mutations
- `console::ConsoleHost` — SSR UI → server
- `otel` telemetry handle

## What not to do

- Do not introduce per-tenant typed aggregates for `/v1` records.
- Do not extract `charter-registry` / `charter-records` crates until module
  dependency direction is clean (registry free of HTTP; Identity documented and
  stable).
- Do not rename every service to `*Aggregate` for ceremony.
