# Setup

This crate exposes the logic for the first-run installation flow (`/v1/metadata/setup`). 

## Current State Audit

The skeleton already exists; this plan is about hardening and extending it, not greenfield design.

**Existing endpoints**
- `POST /v1/metadata/setup`— JWT-gated, runs migrations, creates first admin, mints admin API key, seeds `anonymous` role, stamps `installed_at`.

**Existing tables**
- `setup` — single row, only `installed_at: date`

- `is-installed` is binary; a wizard needs richer progress state.
- No setup-scoped permission — admin role is created mid-flow, so all post-bootstrap steps either reuse the install JWT or fall back to the freshly minted admin token. There's no clean "in-progress setup" auth scope.

## Proposed Plan

### 1. Schema changes — extend `_setup`

Convert `_setup` from a one-row install marker into a setup-state record. Edit `src/betterauth/plugin.ts:67-75`:

```
_setup fields:
  installed_at:       date    (existing — stamped only when wizard completes)
  startedAt:         date    (new — first /v1/metadata/setup POST)
  installedBy:       string  (new — fk to user.id, the first admin)
  installedVersion:  string  (new — Deno.env.get("SNAAPI_VERSION") at install time)
  apiName:           string  (new — operator-supplied display name)
  apiDescription:    string  (new — operator-supplied, optional)
  stepsCompleted:    string  (new — JSON array of completed step ids)
```

Singleton invariant: enforce one row via partial unique index in a migration (`CREATE UNIQUE INDEX _setup_singleton ON _setup ((true));`). Keep advisory-lock serialization in the handler regardless — the index is a backstop, not the primary mechanism.

### 2. Endpoint surface

Split the monolithic POST into a small set of step endpoints, all gated by either the console install JWT (pre-admin) or the first admin's session (post-bootstrap).

| Method | Path | Auth | Purpose |
|---|---|---|---|
| `GET`  | `/v1/metadata/setup` | install JWT **or** admin | Returns `{installed_at, startedAt, stepsCompleted, apiName, apiDescription, version}`. Replaces ad-hoc probing of `is-installed`. |
| `POST` | `/v1/metadata/setup` | install JWT | **Bootstrap step.** Same as today: migrations + first admin + admin API key + anonymous role. Sets `startedAt`, `installedBy`, `installedVersion`. Does NOT yet set `installed_at`. |
| `PATCH`| `/v1/metadata/setup/profile` | admin | Persist `apiName` / `apiDescription`. Idempotent. Adds `"profile"` to `stepsCompleted`. |
| `POST` | `/v1/metadata/setup/invite-teammates` | admin | Batch wrapper around the existing user-invitation plugin. Adds `"team"` to `stepsCompleted`. |
| `POST` | `/v1/metadata/setup/seed` | admin | Optional. Creates a starter resource template (e.g. `posts`, `tasks`) with default permissions. Adds `"seed"` to `stepsCompleted`. |
| `POST` | `/v1/metadata/setup/complete` | admin | Stamps `installed_at`. After this, all other `/v1/metadata/setup/*` endpoints return 409 `ALREADY_INSTALLED`. |

Notes:
- All sub-step endpoints require `installed_at IS NULL` — once complete, only `GET` works.
- Existing `/api/auth/registry/is-installed` stays as the unauthenticated probe (browser-friendly, no JWT needed). `GET /v1/metadata/setup` is the richer authenticated view.
- Keep `POST /v1/metadata/setup` backwards-compatible: if the caller sends `{name, email, password, apiName?, apiDescription?, complete?: true}`, run all steps in one shot. This preserves the current CI/test path (`tests/utils/install_jwt.ts`).

### 3. Input schemas (`src/api/inputs.ts`)

Add alongside the existing `SetupRequest` (line 530):

```
SetupProfileRequest   = { apiName: string(1..100), apiDescription?: string(..500) }
SetupSeedRequest      = { template: "blank" | "blog" | "tasks" | ... }
SetupInviteRequest    = { invitations: [{ email, name, role }] }  // ≤ 20
SetupCompleteRequest  = {}  // empty; existence of POST is the signal
```

`SetupRequest` itself gains optional `apiName`, `apiDescription`, and `complete?: boolean` for the all-in-one path.

### 4. Permissions / authorization

- **Pre-admin steps** (`POST /v1/metadata/setup`): install JWT only. Reuse `verifyInstallJwt(..., "install")`.
- **Post-bootstrap steps** (`/v1/metadata/setup/profile|invite-teammates|seed|complete`):
  - Accept either a valid install JWT (so a console-driven wizard can run them with one credential) **or** the just-minted admin API key.
  - Add a small middleware `requireSetupAuth` in `src/middleware/` that tries install-JWT first, falls back to `authentication + requireRole("admin")`.
  - Reject if `installed_at IS NOT NULL` (HTTP 409, code `ALREADY_INSTALLED`) — matches the existing convention in `handlers_setup.ts:79`.
- No changes to the resource permission model (`_resource_permissions`). The setup endpoints are internal and route-level guarded, not part of the resource ACL system documented in `CLAUDE.md`.

### 5. Rate limiting

Mirror the existing pattern in `api.ts:315`:
- `POST /v1/metadata/setup` — keep current 5 attempts / 15 min per IP.
- `/v1/metadata/setup/*` step endpoints — 20 / 60s per IP (same as `/api/auth/*`).
- `GET /v1/metadata/setup` — no rate limit (cheap, idempotent).

### 6. Migrations and the advisory lock

Today the migration run happens inside `POST /v1/metadata/setup` under `SETUP_LOCK_KEY` (`handlers_setup.ts:31`). Keep that. The new step endpoints don't need migrations — they only mutate already-migrated tables — so they don't need the advisory lock. They just do a single `findMany({model: "_setup"})` + `update`.

The new `installedVersion` column gives us something to gate future schema migrations against in `/v1/_migrate`.

### 7. Tests

Mirror what's already in `tests/integration/`:
- Extend `tests/utils/setup.ts` so `bootstrapAdmin(...)` optionally completes the wizard.
- New integration file `tests/integration/setup_wizard_test.ts` covering: incremental step completion, `stepsCompleted` accumulation, idempotency of `PATCH profile`, 409 once `installed_at` is set, install-JWT vs admin-token auth on each step.
- Concurrency: hit `POST /v1/metadata/setup` twice in parallel — second call must see `ALREADY_INSTALLED` (advisory-lock path already covers this, but add an explicit test).
- The existing `rate_limit_test.ts` already exercises `/v1/metadata/setup`; extend to the new sub-paths.

### 8. OpenAPI / MCP surface

Add entries in `src/openapi/internal.ts` for each new path (mirroring lines 748-760). Once defined there, the MCP setup tools auto-regenerate — the existing `mcp__homes-api__setup_create` will pick up the new shape from the schema, and additional tools (`setup_profile_patch`, etc.) will appear.

### 9. Rollout

1. Migration: add new columns to `_setup` (nullable to avoid breaking existing installs). Backfill `installedBy` from the first admin in `_user` ordered by `createdAt` if `installed_at IS NOT NULL`.
2. Ship the extended `POST /v1/metadata/setup` with backwards-compatible body (apiName/apiDescription optional, complete defaults to `true`) — existing test harnesses keep working.
3. Add new step endpoints.
4. Update console wizard to drive the multi-step flow; remove the `complete: true` default in step 2 once the console no longer relies on the one-shot path.

## Open Questions

- Does the console want server-side enforcement of step order, or is the client allowed to skip / reorder? Current proposal assumes any order, with `stepsCompleted` as a hint only.
- Should `installedBy` survive admin deletion? Proposal: `ON DELETE SET NULL` so audit history isn't lost when the bootstrap admin rotates out.
