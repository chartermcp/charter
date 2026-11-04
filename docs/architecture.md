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
| **Registry** | Resource aggregate (resource + field bindings + permissions), field catalog, schema validation | `kernel::registry` (ports under `registry::resource` / `registry::field_catalog`; services validate-then-persist), `kernel::types` (`ResourceId` / `FieldId`), registry rows in `kernel::db` |
| **Records** | Interpreting schemas against jsonb records: validate, write, query, sideload | `kernel::v1` (`ResourceService`, actor, context) |
| **Identity** | Users, sessions, API keys, password/OAuth flows, principal → actor mapping | Persistence in `kernel::db::auth`; application logic in `server::services::auth` / `server::handlers::auth` |
| **Delivery** | Webhook subscriptions, outbound mail (`MAIL_*`, `mail` queue), job queue, retry policy, delivery workers; process-local SSE fan-out for resource GETs | `kernel::jobs`, webhook metadata; `server::services::mail`; workers in `server::jobs`; `LifecycleBroadcast` / `LifecycleEventBus` |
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

Physical crate extraction waits until this seam is stable; see the crate
extraction gate below. Mapping helper: `server::handlers::auth::actor::actor_from_principal`.
Ledger stamps use [`AuditSubject`](../crates/kernel/src/ledger/repository.rs),
not the data-plane `Actor`.

### Delivery HTTP boundary

Domain services stay in `kernel`; axum routers live in `server`:

| Surface | Domain | HTTP |
| --- | --- | --- |
| Records `/v1` | `kernel::v1::ResourceService`, `LifecycleEvent` | `server::handlers::records` |
| Ledger read | `kernel::ledger::Ledger` | `server::handlers::ledger` |
| Registry `/registry` | `kernel::registry::*`, `RegistryAction` | `server::handlers::metadata` |

**Live data plane:** HTTP `/v1` always goes through `ResourceService` (filters,
checks, sideload, import, webhooks). There is no parallel one-SQL Tower path.

Webhook fan-out takes [`LifecycleEvent`](../crates/kernel/src/v1/lifecycle.rs);
registry mutations append ledger rows via
[`RegistryAction`](../crates/kernel/src/registry/audit.rs).

### Delivery adapters

HTTP (`server`), CLI (`cli`), MCP (`mcp_server`), and the console UI
(`console` via `ConsoleHost`) are delivery adapters. OpenAPI/docs consume
registry read models; they must not own schema rules.

## Ports

Cross-cutting ports keep infrastructure swappable:

- `kernel::db::Database` — DML for Postgres
- `kernel::ledger::Ledger` — audit append/read
- `kernel::jobs::Queue` — background work
- `kernel::v1::WebhookDispatch` — fan-out after record mutations
- `console::ConsoleHost` — SSR UI → server
- `otel` telemetry handle

Registry aggregate ports (implemented by `kernel::db` façades):

- `kernel::registry::ResourceRepository` / `BindingRepository` / `PermissionRepository`
- `kernel::registry::FieldCatalog`

Typed IDs at those boundaries: `kernel::types::{ResourceId, FieldId}`.

Application entry points (thin wrappers over validate-then-persist services):

- `kernel::registry::application` — create/update resource, field, permission, attach
- `kernel::v1::application` — list/get/create/update/replace/delete record helpers

### Consistency

One aggregate save uses one adapter transaction where the db façade already
does (resource create + data table; CSV import staging). Multi-step registry
mutations that must be atomic should gain a transaction inside the adapter (or
a small `UnitOfWork` port) rather than leaking `sqlx::Transaction` into domain.
Job claim/dequeue still uses native pools in `db::queue` (known telemetry gap);
route that through `Database`/`Transaction` when claiming needs port coverage.

### Crate extraction gate

Stay a modular monolith until all of the following hold:

1. `kernel` has no HTTP framework deps (done).
2. Identity seam stays `Principal` (server) → `Actor` (kernel) with
   `AuditSubject` for ledger stamps (done).
3. Registry callers go through ports / application entry points, not raw row
   types as the public domain API (in progress at the edges).

Default: **do not** extract `charter-registry` / `charter-records` / Identity
crates. Revisit only when a second team or a hard dependency firewall requires
compiler-enforced crate boundaries.

## What not to do

- Do not introduce per-tenant typed aggregates for `/v1` records.
- Do not extract `charter-registry` / `charter-records` crates until the
  extraction gate above is satisfied and module edges are clean.
- Do not rename every service to `*Aggregate` for ceremony.
