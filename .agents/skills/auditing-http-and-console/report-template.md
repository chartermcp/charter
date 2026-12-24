# Charter HTTP and Console Audit

Live bug hunt against a freshly seeded Charter instance. Application code was not changed. Tokens below are redacted to prefixes.

## Environment and setup

- Date:
- Host:
- App version (`Cargo.toml`):
- Server:
- Database:
- Exact commands used:

Smoke-check results for `/up`, `/openapi.json`, `/docs`, `/login`.

Seed counts immediately after `db:seed`, and again at the end if audit writes changed them.

## Identities and tokens

| Role | Email | Password | Token name | Prefix |
|---|---|---|---|---|

## Live permission snapshot

Paste the grant matrix dumped after seed. Note seed-specific binding `one_of` and `searchable` flags used during the hunt.

## OpenAPI review

Inventory paths, methods, auth, read-only resources, and error shapes. List spec or docs claims that failed at runtime.

## Request catalog

| Method | URL / body | Auth | Status | Notable response |
|---|---|---|---|---|

Group smoke/spec, JSON:API, auth/account, and session/console.

## Findings

Order by severity. For each confirmed issue:

- Severity
- Surface
- Repro steps or requests
- Expected vs actual
- Impact

## Console UI notes

Routes visited and observed behavior, including desktop and narrow viewport.

## What worked

Short list of surfaces that matched expected behavior.

## Unconfirmed or dropped

Suspicions that did not reproduce, with why.

## Coverage gaps / out of scope

MCP stdio, assistant model calls, license nag, config import/prune, and any probe skipped to avoid locking out the admin account.
