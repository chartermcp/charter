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
`database` services so validation and persistence cannot drift by door.
`kernel` holds the shared types and validators those services use.

## Bounded contexts

These are conceptual ownership boundaries. Registry, records, and jobs share
the `database` crate because they call each other's concrete ports. `kernel`
holds types and validation only.

| Context | Owns | Lives today |
| --- | --- | --- |
| **Registry** | Resource aggregate (resource + field bindings + permissions), field catalog, schema validation | `database::registry` (ports under `registry::resource` / `registry::field_catalog`; services validate-then-persist), `kernel::types` (`ResourceId` / `FieldId`), registry rows in `database::db` |
| **Records** | Interpreting schemas against jsonb records: validate, write, query, sideload | `database::v1` (`ResourceService`, actor, context) |
| **Identity** | Users, sessions, API keys, password/OAuth flows, principal → actor mapping | Persistence in `database::db::auth`; application logic in `charter_http::services::auth` / `charter_http::handlers::auth` |
| **Delivery** | Webhook subscriptions, outbound mail (`MAIL_*`, `mail` queue), job queue, retry policy, delivery workers; process-local SSE fan-out for resource GETs | `database::jobs`, webhook metadata; `charter_http::services::mail`; workers in `charter_http::jobs`; `LifecycleBroadcast` / `LifecycleEventBus` |
| **Audit** | Append-only ledger of mutations | `database::ledger` |
| **Observability** | Traces, metrics, logs | `otel` crate |

### Aggregate note (Registry)

The primary aggregate root is a **Resource** together with its per-resource
**field bindings** and **permissions**. Field *definitions* are a shared
catalog (reusable across resources), not owned children of one resource.
`ResourceWithRelations` is the aggregate read model loaded for authorization
and control-plane views.

### Identity seam

Kernel data-plane code speaks only [`Actor`](../crates/database/src/v1/actor.rs)
(and `registry::authz::Claims`). The server resolves HTTP credentials into a
`Principal`, then maps that to `Actor` in middleware before records handlers
run. Do not pull `Principal` into `database` or `kernel`.

| Layer | Location |
| --- | --- |
| Persistence | `crates/database/src/db/auth/` (`Users`, `Sessions`, `ApiKeys`, …) |
| Application | `crates/http/src/services/auth/` |
| HTTP | `crates/http/src/handlers/auth/` (`Principal`, sign-in/up, tokens) |
| Edge mapping | `crates/http/src/middleware/resource_context.rs` → `Actor` |

Mapping helper: `charter_http::handlers::auth::actor::actor_from_principal`.
Ledger stamps use [`AuditSubject`](../crates/database/src/ledger/repository.rs),
not the data-plane `Actor`.

### Delivery HTTP boundary

Domain services stay in `database`; axum routers live in `charter_http`:

| Surface | Domain | HTTP |
| --- | --- | --- |
| Records `/v1` | `database::v1::ResourceService`, `LifecycleEvent` | `charter_http::handlers::records` |
| Ledger read | `database::ledger::Ledger` | `charter_http::handlers::ledger` |
| Registry `/registry` | `database::registry::*`, `RegistryAction` | `charter_http::handlers::metadata` |

**Live data plane:** HTTP `/v1` always goes through `ResourceService` (filters,
checks, sideload, import, webhooks). There is no parallel one-SQL Tower path.

Webhook fan-out takes [`LifecycleEvent`](../crates/database/src/v1/lifecycle.rs);
registry mutations append ledger rows via
[`RegistryAction`](../crates/database/src/registry/audit.rs).

### Delivery adapters

HTTP (`charter_http`), CLI (`cli`), MCP (`mcp`), and the console UI
(`console` via `ConsoleHost`) are delivery adapters. OpenAPI/docs consume
registry read models; they must not own schema rules.

## Ports

Cross-cutting ports keep infrastructure swappable:

- `database::db::Database` — DML for Postgres
- `database::ledger::Ledger` — audit append/read
- `database::jobs::Queue` — background work
- `database::v1::WebhookDispatch` — fan-out after record mutations
- `console::ConsoleHost` — SSR UI → server
- `otel` telemetry handle

Registry aggregate ports (implemented by `database::db` façades):

- `database::registry::ResourceRepository` / `BindingRepository` / `PermissionRepository`
- `database::registry::FieldCatalog`

Typed IDs at those boundaries: `kernel::types::{ResourceId, FieldId}`.

Application entry points (thin wrappers over validate-then-persist services):

- `database::registry::application` — create/update resource, field, permission, attach
- `database::v1::application` — list/get/create/update/replace/delete record helpers

### Consistency

One aggregate save uses one adapter transaction where the db façade already
does (resource create + data table; CSV import staging). Multi-step registry
mutations that must be atomic should gain a transaction inside the adapter (or
a small `UnitOfWork` port) rather than leaking `sqlx::Transaction` into domain.
Job claim/dequeue still uses native pools in `db::queue` (known telemetry gap);
route that through `Database`/`Transaction` when claiming needs port coverage.

### Crate extraction gate

Stay a modular monolith until all of the following hold:

1. `kernel` and `database` have no HTTP framework deps (done).
2. Identity seam stays `Principal` (`charter_http`) → `Actor` (`database::v1`) with
   `AuditSubject` for ledger stamps (done).
3. Registry callers go through ports / application entry points, not raw row
   types as the public domain API (in progress at the edges).

Registry, records, and jobs stay in `database`. Do not extract separate
`charter-registry`, `charter-records`, or Identity crates: `v1` dispatches
jobs whose context holds `Database` and `Ledger`, so those crates would cycle.

## What not to do

- Do not introduce per-tenant typed aggregates for `/v1` records.
- Do not extract `charter-registry` / `charter-records` crates until the
  extraction gate above is satisfied and module edges are clean.
- Do not rename every service to `*Aggregate` for ceremony.
