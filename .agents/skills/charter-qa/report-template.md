# Charter QA Report

Live QA pass against a freshly seeded Charter instance. Application code was left unchanged. Tokens below are redacted to prefixes.

## Environment and setup

- Date:
- Host:
- App version (`Cargo.toml`):
- Server:
- Database:
- `.env` `CHARTER_*` flags that affect this hunt:
- Exact commands used:

Smoke-check results for `/up`, `/openapi.json`, `/docs`, `/login`, `/llms.txt`, and `list`.

Seed counts immediately after `db:seed`, and again at the end if QA writes changed them.

## Identities and tokens

| Role | Email | Password | Token name | Prefix |
|---|---|---|---|---|

## Live permission snapshot

Paste the grant matrix from the post-seed `config:export`. Note seed-specific binding `one_of` and `searchable` flags used during the hunt.

## Coverage matrix

| Surface | Identity | Happy path | Refusal / edge | Result |
|---|---|---|---|---|
| CLI | local operator | | | pass / fail / skip |
| `/v1` | admin / editor / user / viewer / guest | | | |
| `/api` and session | | | | |
| MCP HTTP | admin / editor / user | | | |
| MCP stdio | local operator | | | |
| OpenAPI, `/docs`, llms | guest | | | |
| Console UI | admin / member / guest | | | |

## OpenAPI, docs, and llms

Inventory paths, methods, auth, read-only resources, and error shapes. List spec or docs claims that failed at runtime.

## CLI notes

Commands run, `--json` checks, error codes, and any prompt or hang.

## MCP notes

`tools/list` by caller, record-tool grants vs `/v1`, stdio vs HTTP, and token refusal.

## Request catalog

| Surface | Method / command / tool | Auth | Status or exit | Notable response |
|---|---|---|---|---|

Group smoke/spec, JSON:API, auth/account, MCP, CLI, and session/console.

## Findings

Order by severity. For each confirmed issue:

- Severity
- Surface
- Repro steps, commands, or requests
- Expected vs actual
- Impact
- Whether another surface shows the same bug

## Console UI notes

Routes visited and observed behavior, including desktop and narrow viewport.

## What worked

Short list of surfaces that matched expected behavior.

## Unconfirmed or dropped

Suspicions that did not reproduce, with why.

## Coverage gaps / out of scope

Skipped cells from the matrix, with why. Include model-backed Assistant replies, live SSO, license verification against a public host, config apply/prune, `charter new`, and any probe skipped to avoid locking out the admin account.
