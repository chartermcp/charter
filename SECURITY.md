# Charter Security Audit

**Date:** 2026-08-17
**Scope:** Core application — `src/` and `crates/` (auth/identity, data plane, control
plane, MCP surface, OpenAPI/docs, CSV/Excel import, webhooks). Docker/compose and
local dev services were explicitly out of scope.
**Method:** Multiple independent code-review passes over each subsystem, followed by
first-hand verification of every Critical and High finding against the source. No
dynamic testing was performed; findings are from static analysis with traced
data-flow from the HTTP boundary to the sink.
**Deployment context:** Charter is currently **directly exposed** to clients (no
reverse proxy normalizing forwarded headers or capping request bodies), with mTLS
planned. Severities below assume this worst-case posture.

**Status (2026-08-18):** every finding below is **remediated except L1**, which is
deferred by decision (see its entry). C1, C2 and H1–H3/H5 landed first; this round
closed H4 and all of M1–M10 and L2–L7. Findings keep their original text so the
report still reads as the audit it was; a **Status** line under each Critical and
High says what changed, and [Remediation status](#remediation-status) at the end
carries the full table plus the operator-facing changes an upgrade needs.

---

## Executive summary

Charter's cryptographic and injection-defense foundations are strong: Argon2id
password hashing, CSPRNG tokens, hashed API keys, hardened OIDC/JWT validation,
PKCE + constant-time OAuth state handling, a cleanly isolated control plane, and a
data layer with **no SQL injection** (dynamic identifiers pass through strict
allowlists; all values are bound parameters).

The serious problems are **authorization-logic gaps**, not memory-safety or injection
bugs:

- **Two Critical broken-access-control issues.** The row-level ownership mechanism
  (`filters`) is enforced on writes but **never on reads**, so "you may only see your
  own rows" degrades to "anyone may read every row." Separately, the write-time
  ownership mechanism (`checks`) is parsed and stored but **never enforced**, letting
  a caller forge the owner of records they create.
- **Five High issues** on the authentication and outbound-request surface: the main
  browser login has no brute-force throttle; webhook delivery is a blind-SSRF
  primitive; rate-limiting trusts a spoofable client header; the MCP tool surface
  bypasses the permission model entirely; and a timing side channel enables user
  enumeration.

The two Criticals compound: because `checks` is not enforced (C2), a caller can plant
records owned by a victim, and because `filters` is not enforced on reads (C1), the
same caller — or any caller — can then read everyone's data anyway.

### Findings at a glance

| ID | Severity | Title |
|----|----------|-------|
| C1 | Critical | Row-level permission `filters` never applied on reads (IDOR) |
| C2 | Critical | `permission.checks` parsed but never enforced → ownership mass-assignment |
| H1 | High | `/api/auth/sign-in/email` has no brute-force throttle |
| H2 | High | SSRF in webhook delivery (no internal-IP / redirect / rebind guard) |
| H3 | High | Rate limiting keyed on spoofable `X-Forwarded-For` / `X-Real-Ip` |
| H4 | High | MCP `get_record`/`list_records` bypass the permission/field/row model |
| H5 | High | Timing-based user enumeration (Argon2 runs only for known emails) |
| M1 | Medium | Unbounded `_offset` + unindexed JSONB predicates → query-cost DoS |
| M2 | Medium | No request body-size limit; CSV import row cap is ineffective |
| M3 | Medium | `change-password` current-password check has no throttle |
| M4 | Medium | `charter dev` binds `0.0.0.0`, gated only by an `APP_ENV` string match |
| M5 | Medium | OAuth state cookie is signed but not encrypted (PKCE verifier readable) |
| M6 | Medium | Weak default password policy (min length 8, no complexity/breach check) |
| M7 | Medium | Missing `UNIQUE(provider_id, account_id)` → OAuth-linking race |
| M8 | Medium | Resource delete never drops the data table → data resurrection on name reuse |
| M9 | Medium | `like`/`ilike` filters are unescaped pass-through → query-cost DoS |
| M10 | Medium | `json`-typed CSV cells parsed with no size/depth cap |
| L1 | Low | Session tokens stored in plaintext in the DB (API keys are hashed) |
| L2 | Low | Unauthenticated OpenAPI/docs discloses full schema; `?registry=true` shows admin paths |
| L3 | Low | No security response headers (nosniff, frame-options, CSP) or explicit CORS |
| L4 | Low | `COOKIE_SIGNING_KEY` prod fallback is per-process random; doc comment is inaccurate |
| L5 | Low | OIDC `nbf` claim not validated |
| L6 | Low | `metadata::router` is "deliberately ungated"; no test asserts every mount is gated |
| L7 | Low | `safe_table_name` not idempotent; `DbFilterValue` mismatch degrades to `NULL` |

---

## Critical

### C1 — Row-level permission `filters` are never applied on reads (IDOR)

**Status: FIXED.** `filters_to_db` merges the permission's clauses into the list
query (so pagination totals stay correct), `show` runs `row_matches_filters` and
404s on mismatch, and sideloads apply the same check instead of skipping claim
clauses. Covered by `tests/tests/permissions_enforcement.rs` and `include.rs`.

**Severity:** Critical — broken object-level authorization (OWASP API1:2023).
**Location:** `crates/server/src/services/resource/mod.rs:133-207` (`index`, `show`);
`crates/server/src/services/resource/sideload.rs:295-339`
(`coerce_permission_filters`); the only enforcement site is
`crates/server/src/services/resource/mod.rs:448-476` (`load_writable_row`), reached
only by `replace`/`update`/`destroy`.

A permission row can declare a row-level ownership filter, the system's documented
mechanism for scoping rows to their owner. For example (from `examples/config.yaml`):

```yaml
- resourceName: favorites
  role: user
  action: read
  fields: [property_id, user_id]
  filters:
    - { field: user_id, operator: eq, claim: id }   # "only rows I own"
```

The middleware (`middleware/resource_context.rs:155-168`) correctly loads this into
`ResourceContext.filters` for every action, including `read`. But the read handlers
never consult it:

- `index` builds its query from `opts.to_db()`, which is derived **solely** from
  client `?field__op=` query params (`http/list_query.rs`); `ctx.filters` is never
  merged in.
- `show` calls `self.db.get(resource_name, id)` with no filter at all.
- `filters::row_matches_filters` — the only code that evaluates `permission.filters`
  — is invoked exclusively from `load_writable_row` (writes).
- Sideloading (`?include=`) explicitly **drops** `claim`-based filter clauses
  ("claim-based permission filters not yet supported in includes (v1); skipping
  clause") rather than failing closed.

**Attack scenario.** An ordinary authenticated `user`:

```
GET /v1/favorites            → returns every user's favorites, not just their own
GET /v1/favorites/{any-id}   → returns another user's row (should be 404)
```

Every resource whose `read` permission relies on `filters` for ownership/tenant
scoping is fully exposed. The gap is asymmetric and easy to miss: a tester who only
exercises `PATCH`/`DELETE` sees correct 404s, because the write path enforces the
same filter correctly.

**Remediation.** Apply the permission filter on `index`, `show`, and includes.
Preferred: translate the `claim`/value clauses into bound SQL predicates merged into
`DbListQuery` (so pagination `total` stays correct), reusing `filters::resolve_claim`
to resolve the claim against the request `Principal`. For `show`, run
`row_matches_filters` after the fetch and return `NotFound` on mismatch (matching the
write path's 404-not-403 discipline). For includes, resolve claim clauses too, or
fail the include closed (400) when a claim cannot be resolved. Add integration tests
that exercise `GET` list, `GET` show, and `?include=` — not just `DELETE`.

### C2 — `permission.checks` is parsed and stored but never enforced (ownership mass-assignment)

**Status: FIXED.** `services/resource/checks.rs` resolves each check and overwrites
the projected attribute on create/replace/update and on every CSV import row, so a
client-supplied owner is replaced rather than trusted. `ctx.checks` is no longer
`#[expect(dead_code)]`.

**Severity:** Critical — privilege/identity spoofing via mass assignment.
**Location:** `crates/server/src/context.rs:56-58`
(`checks: Option<Value>` marked `#[expect(dead_code)]`, "carried for parity, not yet
consumed"); `crates/server/src/services/resource/mod.rs` (`create`, `replace`,
`update`, `import_dispatch`) — no reference to `ctx.checks`;
`crates/server/src/services/resource/validate.rs` (projects/validates shape only).

`checks` is the write-time counterpart to `filters`. It is documented
(`examples/config.yaml:261-265`) as: *"When a check has operator=eq and a
claim/value, the field becomes OPTIONAL in the input schema and the claim/value is
auto-injected (overriding any client-supplied value — this is intentional)."* It is
fully modeled and round-tripped through the registry CRUD API, so a schema author
believes it is active — but at request time it is inert.

**Attack scenario.** With a config granting role `user` create on `posts` with
`fields: [..., author_id]` and `checks: [{field: author_id, operator: eq, claim: id}]`
(intent: `author_id` is forced to the caller's id):

```http
POST /v1/posts
{"data":{"type":"posts","attributes":{"title":"hi","body":"...","author_id":"<victim-uuid>"}}}
```

succeeds and creates a post attributed to the victim. The same applies to CSV import,
which the example config notes requires the ownership column to be present in the
file. Combined with C1, an attacker can both forge ownership and read everyone's rows.

**Remediation.** Enforce `checks` in the write path (create/replace/update) and in
CSV import before persistence: for each `{field, operator: eq, claim|value}`, resolve
the value (reuse `filters::resolve_claim` for `claim`) and **overwrite** the projected
attribute with the resolved value (the documented "auto-inject, override client
input" behavior), or reject with 422/403 on a conflicting supplied value. Fail closed
when a claim can't be resolved (e.g. a service account on `claim: id`). Add tests
mirroring the existing `filters.rs` claim-resolution suite.

---

## High

### H1 — `/api/auth/sign-in/email` has no brute-force throttle

**Status: FIXED.** `check_and_throttle_both` runs before the Argon2 verification,
with `record_failure_both` on every failure branch — the same pattern `token.rs`
uses, plus a global bucket so IP rotation can't multiply the budget.

**Severity:** High. **Location:** `crates/server/src/handlers/auth/sign_in.rs:21-88`.

The primary browser login path looks up the user, fetches the stored Argon2id hash,
and calls `password::verify` with **no** `throttle::check_and_throttle` /
`record_failure`. By contrast `handlers/auth/token.rs` and `handlers/admin/dev_token.rs`
both throttle at 5 attempts / 15 minutes before hashing. An attacker can submit
unlimited password guesses against any known email at `sign-in/email`, bounded only
by Argon2id's per-attempt cost — a viable online-guessing / credential-stuffing
vector with no lockout, CAPTCHA, or backoff.

**Remediation.** Apply the same throttle pattern used in `token.rs`, scoped
`"sign-in:{email}"`, checked before the Argon2 verification.

### H2 — SSRF in webhook delivery

**Status: FIXED.** `jobs/ssrf.rs` resolves the host and rejects loopback, private,
CGNAT, link-local (including the metadata address) and IPv4-mapped-v6 targets before
every dispatch, and at create/update. Redirects are disabled outright. Operators who
genuinely need internal targets opt in with `CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS`,
which relaxes addresses but never the http/https scheme check. Residual: the vetted
address is not pinned for the connect, so DNS rebinding is still theoretically open.

**Severity:** High (blind SSRF). **Location:**
`crates/server/src/jobs/webhook_delivery.rs:91-116`;
`crates/validation/src/rules.rs:56-78` (`http_url`).

The only validation applied to a webhook URL is `http_url`, whose own doc comment
says *"Pair this with a runtime SSRF guard before actually dispatching."* No such
guard exists. The delivery job builds the request straight from the stored
`webhook.url` using a `reqwest::Client` with no redirect-policy override (defaults to
following redirects) and no host/IP denylist, and forwards attacker-controlled
headers (free-form JSONB) verbatim.

Webhook registration is gated by `require_admin`, so this needs a control-plane
token — but tenant-configurable delivery targets are exactly webhooks' purpose, and
a single phished/compromised admin token turns the worker (running inside the trusted
network) into a request proxy for `http://169.254.169.254/latest/meta-data/...`,
`http://127.0.0.1:<port>`, RFC1918 hosts, or an external domain that 302-redirects to
them. Even though the response body is not echoed back (blind), success/failure timing
enables internal reconnaissance and POSTs to internal services that trust the app's
source IP.

**Remediation.** Before dispatch (and at create/update for fast feedback): disable
automatic redirects (`reqwest::redirect::Policy::none()`) or validate each hop;
resolve the host and reject loopback, link-local (169.254.0.0/16, `fd00::/8`),
RFC1918, `0.0.0.0`, multicast, and the cloud-metadata address; use the
DNS-rebinding-safe pattern (resolve once, connect to the resolved IP, re-validate on
redirect). Consider an operator-configurable destination allowlist.

### H3 — Rate limiting trusts spoofable `X-Forwarded-For` / `X-Real-Ip`

**Status: FIXED.** Throttling keys on the real TCP peer from `ConnectInfo`;
`X-Forwarded-For`/`X-Real-Ip` are honoured only from peers listed in
`CHARTER_TRUSTED_PROXIES`, which is empty by default.

**Severity:** High (given direct exposure). **Location:**
`crates/server/src/handlers/auth/mod.rs:62-84` (`client_ip`);
`crates/server/src/services/auth/throttle.rs`.

`client_ip` takes the client-supplied `X-Forwarded-For` (first hop) or `X-Real-Ip`
unconditionally — its own comment notes it is "spoofable without a trusted proxy
stripping XFF upstream." The throttle for `/api/auth/token` and `/api/admin/dev-token`
buckets by `(scope, ip)`. Because Charter is directly exposed, a client can send a
fresh random `X-Forwarded-For` per request, landing each attempt in a new bucket and
defeating the 5-attempt cap entirely — unlimited online password guessing.

**Remediation.** Derive the client IP from the real TCP peer address
(`axum::extract::ConnectInfo<SocketAddr>`, wired via
`into_make_service_with_connect_info`), honoring `X-Forwarded-For`/`X-Real-Ip` only
when the peer is in a configured trusted-proxy set (empty by default). Add a secondary
throttle bucket keyed on `scope` alone so IP rotation cannot yield unlimited attempts.
Planned mTLS complements but does not replace peer-address keying.

### H4 — MCP tool surface bypasses the authorization model

**Status: FIXED.** MCP reads now resolve permissions, project fields, and apply row
filters as the role named by `CHARTER_MCP_ROLE`, which has no default. See
[H4 — how MCP reads are now authorized](#h4--how-mcp-reads-are-now-authorized).

**Severity:** High. **Location:** `crates/mcp_server/src/service/mod.rs:148-212`
(`get_record`, `list_records`); `crates/mcp_server/src/service/query.rs`.

The MCP `get_record`/`list_records` tools call the raw `Database` port directly with
no `ResourceContext`: no permission lookup, no `project_fields`, no
`row_matches_filters`, and no `resource.enabled` check. Field-level restrictions,
row-level ownership filters, and disabled resources (which the HTTP data plane 404s)
are all bypassed. Over HTTP the surface is gated by `require_admin`, so exposure is to
admin principals — but the fine-grained model is entirely absent, and over `stdio`
(`charter mcp`) there is no auth beyond `DATABASE_URL`.

**Remediation.** Route MCP reads through the same resource-context checks as the HTTP
data plane (resource lookup + `enabled` check at minimum; ideally full permission /
field / row scoping), or explicitly scope MCP as full-DB-admin and add a test
asserting `/mcp` is unreachable without `require_admin`. Once C1/C2 make the HTTP
plane correct, MCP must not remain a bypass.

### H5 — Timing-based user enumeration

**Status: FIXED.** `password::verify_dummy` runs an Argon2 verification against a
fixed hash on the unknown-email and no-password-set branches, so both paths cost the
same.

**Severity:** High (given direct exposure). **Location:**
`crates/server/src/handlers/auth/sign_in.rs:36-53`, `token.rs:45-60`,
`admin/dev_token.rs`.

Response bodies are correctly uniform for unknown-email vs wrong-password (good — no
enumeration via content). But an unknown email short-circuits **before** any Argon2id
hashing, while a known email always pays the ~tens-of-milliseconds Argon2 cost. This
timing difference is remotely measurable and enables account/email enumeration for
targeted credential-stuffing.

**Remediation.** On the unknown-email / no-password branches, perform a dummy Argon2id
verification against a fixed precomputed hash so both paths take indistinguishable
time.

---

## Medium

- **M1 — Unbounded `_offset` + unindexed JSONB predicates → DoS.**
  `crates/server/src/http/list_query.rs` clamps `_limit` to 1000 but does not cap
  `_offset`; filters/sorts compile to `(data->>'field')::type` predicates over JSONB
  that are indexed only when a matching expression index exists. Large `_offset` or
  wildcard filters force expensive scans at near-zero attacker cost. **Fix:** cap
  `_offset` (or require keyset pagination past a threshold), consider a
  `statement_timeout` on the data-plane pool, and index or reject filter/sort on
  unindexed fields.

- **M2 — No request body-size limit; ineffective CSV row cap.**
  No `DefaultBodyLimit` is configured (relies on the axum default), and the CSV import
  row cap only trips on `i32` overflow (~2.1B rows) — effectively never
  (`crates/server/src/services/resource/mod.rs:555-561`). A dense CSV within the
  default body limit still stages hundreds of thousands of rows in one transaction and
  fans out thousands of jobs. Given direct exposure this is a real amplification
  vector. **Fix:** set an explicit `DefaultBodyLimit` and a real `MAX_IMPORT_ROWS`
  checked right after validation (the `TooManyRows`/413 path already exists).

- **M3 — `change-password` has no throttle** on the current-password check
  (`crates/server/src/handlers/auth/change_password.rs:56`). A session-only compromise
  (stolen/shared cookie) can brute-force the current password with no lockout, then
  rotate it and revoke other sessions. **Fix:** throttle, scoped by session/user id.

- **M4 — `charter dev` binds `0.0.0.0` and is gated only by an `APP_ENV` string match**
  (`crates/cli/src/commands/dev.rs`, `crates/server/src/services/auth/config.rs`).
  Running `charter dev` against a production DB with `APP_ENV` unset exposes a
  password-based control-plane login on all interfaces. **Fix:** default `dev` to
  `127.0.0.1`; add an independent production signal (e.g. refuse when the DB already
  has admin rows) or require an explicit override flag.

- **M5 — OAuth state cookie is signed but not encrypted**
  (`crates/server/src/services/auth/oauth/state.rs`). The payload includes the PKCE
  verifier; signing prevents tampering but not disclosure. `HttpOnly` mitigates the
  main path. **Fix:** use an encrypted (`PrivateCookieJar`) cookie so the verifier is
  confidential too.

- **M6 — Weak default password policy** (`crates/credentials/src/lib.rs:53-64`): min
  length 8, no complexity or breach-list check by default. Combined with H1/H3 this
  raises online-guessing risk. **Fix:** stronger defaults (length ≥ 12 and/or a breach
  check) or prominent deployment guidance.

- **M7 — Missing `UNIQUE(provider_id, account_id)`** on `metadata_accounts`
  (`crates/db/src/auth/schema.rs:177` is a plain index) with a check-then-insert in
  `oauth/flow.rs:391-420`. Concurrent callbacks for the same external identity can
  create duplicate account rows, after which logins resolve nondeterministically.
  **Fix:** add the unique constraint and switch to `INSERT ... ON CONFLICT`.

- **M8 — Resource delete never drops the data table**
  (`crates/registry/src/resources.rs:99-101`; `ensure_table` uses
  `CREATE TABLE IF NOT EXISTS`). Deleting resource `posts` and later creating a new
  `posts` reuses the same `posts` table, resurrecting the old rows under the new
  permission model. **Fix:** drop/rename the table on delete, or refuse to reuse a
  name whose table still has rows.

- **M9 — `like`/`ilike` filters are unescaped pass-through**
  (`crates/server/src/http/list_query.rs:363-367`; same in MCP). Not injection (values
  are bound), but callers control the raw LIKE pattern, enabling expensive full-scan
  patterns. **Fix:** prefer the escaped `contains`/`starts_with`/`ends_with`; cap
  pattern length / wildcard density.

- **M10 — `json`-typed CSV cells parsed with no size/depth cap**
  (`crates/csv_import/src/coerce.rs:103-110`). String/text cells have length limits;
  `json` cells do not before `serde_json` parsing. **Fix:** apply a length ceiling and
  an explicit recursion limit before parsing.

---

## Low / Informational

- **L1 — Session tokens stored in plaintext** in `session.token`
  (`crates/server/src/services/auth/tokens.rs`), while API keys are SHA-256 hashed. A
  DB read (SQLi elsewhere, backup leak) yields live sessions. **Fix:** consider hashing
  session tokens at rest as API keys are.

- **L2 — Unauthenticated OpenAPI/docs schema disclosure**
  (`crates/server/src/handlers/openapi.rs`). Lists all enabled resources and their
  fields to anonymous callers; `?registry=true` additionally documents the admin-only
  `/v1/metadata/*` path shapes (no live permission data). Permission filters/roles do
  **not** leak. Likely intentional as a public reference — confirm intent, and consider
  gating `?registry=true` behind `require_admin`.

- **L3 — No security response headers or explicit CORS**
  (`crates/server/src/router.rs`, `lib.rs`): no `X-Content-Type-Options: nosniff`,
  `X-Frame-Options`/CSP `frame-ancestors`, or explicit `CorsLayer` (Askama
  auto-escaping is intact, so no template XSS). **Fix:** add a `tower_http` header layer
  and an explicit CORS policy, especially for the `/docs` HTML.

- **L4 — `COOKIE_SIGNING_KEY` production fallback** generates a per-process random key
  when unset (invalidates all sessions on every restart) rather than failing closed;
  the field doc says "padded/truncated to 64 bytes" but `Key::from` actually panics on
  a key under 64 bytes (`crates/server/src/services/auth/config.rs:52-74`). **Fix:**
  fail closed in production when unset; correct the doc comment.

- **L5 — OIDC `nbf` not validated** (`crates/oidc/src/claims.rs`, `validator.rs`): the
  `Claims` struct omits `nbf`, so a future-dated `nbf` is not enforced (low impact;
  `iat`/`exp`/max-lifetime bound most abuse). **Fix:** add an optional `nbf` field so
  `jsonwebtoken` validates it.

- **L6 — `metadata::router` is "deliberately ungated"** and relies on every caller
  wrapping it with `require_admin` (`crates/server/src/handlers/metadata/mod.rs`,
  `lib.rs`). Currently correct, but fragile. **Fix:** add a test asserting every mount
  point carries `require_admin`.

- **L7 — Minor foot-guns:** `safe_table_name` is not idempotent (re-applying yields a
  different table — `crates/db/src/name.rs`); `DbFilterValue` type mismatches degrade
  to `NULL`/empty instead of erroring (`crates/db/src/query.rs:119-147`), which could
  mask a future parser bug. **Fix:** make `safe_table_name` idempotent (or use a
  construct-once newtype); return an internal error on mismatch instead of `NULL`.

---

## What is done well

- **Password hashing:** Argon2id with OWASP-recommended parameters (m=19456 KiB, t=2,
  p=1), unique `OsRng` salt per hash, constant-time verification.
- **Tokens & API keys:** 256-bit CSPRNG (`rand::rng()`); API keys SHA-256-hashed at
  rest and looked up by indexed equality (appropriate for high-entropy secrets).
- **OIDC/JWT validation:** asymmetric-algorithm allowlist checked *before* any key
  fetch (blocks `alg:none` / algorithm confusion), mandatory `kid`, required
  `iss`/`aud`/`exp`/`sub`, a server-side max-lifetime cap independent of the issuer's
  `exp`, and a JWKS discovery step that cross-checks the discovery document's `issuer`
  against the configured one. Strong negative-case test coverage.
- **OAuth client flow:** PKCE (S256) always sent; CSRF `state` compared with
  `subtle::ConstantTimeEq` and bound to a specific provider; redirect targets validated
  against an exact-origin trusted-origin allowlist (subdomain/suffix bypasses tested);
  social login refuses to link to an existing account unless the provider vouches the
  email is verified.
- **Control plane:** a fully separate credential/extractor path from the data plane
  (neither plane's credentials work on the other); fails closed with no issuer
  configured; audience mandatory; admin status re-verified from the DB uncached on
  every request; uniform 401 with no distinguishing signal.
- **No SQL injection:** every dynamic identifier passes through `safe_table_name` /
  `is_safe_field_name` / the registry `identifier()` allowlist, filter/sort fields are
  validated twice (registry allowlist + syntactic check), and all values are bound via
  `QueryBuilder::push_bind`. The one required DDL literal path uses explicit escaping
  with NUL rejection.
- **Other hardening:** write-path 404-not-403 discipline to avoid existence oracles;
  `serde_json` recursion limit on request bodies; CSV parsing offloaded via
  `spawn_blocking`; `MAX_LIMIT` (1000) and include `MAX_DEPTH` (3) caps; a deliberate
  `.persistent(false)` to avoid a sqlx prepared-statement JSONB type-poisoning bug; no
  secret/credential logging observed; webhook HMAC signing correct and the signing
  secret never serialized back to clients.

---

## Remediation status

Original priority was P0: C1–C2; P1: H1–H5; P2: M1–M10 (M2 elevated given direct
exposure); P3: L1–L7. All are now closed except L1.

| ID | Status | How |
|----|--------|-----|
| C1 | Fixed | `permission.filters` enforced on `index`/`show`/`?include=` |
| C2 | Fixed | `permission.checks` enforced on create/replace/update + CSV import |
| H1 | Fixed | `/sign-in/email` throttled like `/token` |
| H2 | Fixed | `jobs/ssrf.rs`, redirects disabled, internal targets rejected |
| H3 | Fixed | Throttle keys on the real peer IP; `CHARTER_TRUSTED_PROXIES` allowlist |
| H4 | Fixed | MCP reads act as `CHARTER_MCP_ROLE` (below) |
| H5 | Fixed | Dummy Argon2 verify on the unknown-email branches |
| M1 | Fixed | `_offset` capped; optional `CHARTER_STATEMENT_TIMEOUT_MS` |
| M2 | Fixed | Explicit body limit (larger on `/import`); real `MAX_IMPORT_ROWS` |
| M3 | Fixed | `change-password` throttled, keyed on the session's user id |
| M4 | Fixed | `dev` binds `127.0.0.1`; refuses when the DB already has admins |
| M5 | Fixed | OAuth state cookie encrypted (`PrivateCookieJar`) |
| M6 | Fixed | Default password minimum raised to 12 |
| M7 | Fixed | `UNIQUE(provider_id, account_id)` + `INSERT … ON CONFLICT` |
| M8 | Fixed | Resource delete drops the data table |
| M9 | Fixed | `like`/`ilike` patterns capped by length and wildcard count |
| M10 | Fixed | `json` CSV cells capped by length and nesting depth |
| L1 | **Deferred** | See below |
| L2 | Fixed | `?registry=true` requires admin; the base spec stays public |
| L3 | Fixed | `nosniff`, `X-Frame-Options`, CSP `frame-ancestors`, `Referrer-Policy`, explicit CORS |
| L4 | Fixed | Production without `COOKIE_SIGNING_KEY` refuses to start; doc corrected |
| L5 | Fixed | `nbf` added to `Claims` and validated |
| L6 | Fixed | Test asserts every `registry_router` route 401s unauthenticated |
| L7 | Fixed | `DbFilterValue` mismatch errors; `safe_table_name` idempotent since the table-naming swap |

### L1 — deferred by decision

Session tokens remain plaintext in `session.token`. Hashing them at rest invalidates
every live session the moment it deploys, logging all users out. The residual risk is
unchanged and accepted for now: anyone who can read the `metadata_sessions` table (a backup
leak, or SQL injection introduced later) gets usable sessions. API keys are still
hashed. Revisit alongside a release that can absorb a forced re-login.

### L7 — `safe_table_name` is now idempotent

The `DbFilterValue` half is fixed, and it was the half that mattered: a mismatched
value used to bind `NULL`, and for `Nin` that compiled to `<> ALL(ARRAY[])` — always
true — so a malformed "not in" filter silently returned **every** row. It now errors.

The `safe_table_name` half is now fixed too. The blocker was the unconditional `_`
prefix: making the function idempotent would have collapsed `_private` from
`__private` onto `_private`, colliding with a resource named `private`. The
table-naming swap removed that prefix — resource tables are named verbatim and Charter's own tables
carry `metadata_` instead — so `_private` and `private` are distinct without it and
the collision cannot arise. `f(f(x)) == f(x)` now holds for every input, pinned by
`is_idempotent_on_reapplication` and `a_leading_underscore_is_preserved_not_doubled`.

The namespace guarantee the prefix used to provide moved to
`registry::rules::not_reserved_table_prefix`, which refuses a resource named
`metadata_*`, backed by a second refusal in `db` (`Error::ReservedTableName`) for
callers that reach `Manager::ensure_table` without going through validation.

### H4 — how MCP reads are now authorized

`get_record`/`list_records` no longer read straight through the `db::Database` port.
The shared authorization logic moved to `registry::authz` (`pick_permission`,
`project_fields`, `row_matches_filters`, `filters_to_db`) so the HTTP data plane and
the MCP surface cannot drift — `crates/server` depends on `crates/mcp_server`, so
`registry`, which both already depend on, is the only shared home. Claim resolution
went behind a `Claims` trait; `Principal` implements it for HTTP.

MCP tool calls carry no per-request principal, so they act as one configured role,
`CHARTER_MCP_ROLE`. There is **no default**: unset, both read tools refuse. With a
role set they return only the fields that role's `read` permission grants and honour
its row filters. A `claim:`-based filter has no caller to resolve against and so
matches nothing — that resource reads as empty over MCP rather than unfiltered.

### Also fixed, found while remediating

- `sign_up.rs` guarded the duplicate-email race on constraint `idx_user_email`, but
  the index is `metadata_idx_users_email` (`idx_users_email` before the table-naming swap). The guard had never fired, so two simultaneous
  signups for one address returned a 500 instead of the uniform 422 that exists
  specifically to avoid an account-existence oracle.
- The same race was unhandled in the OAuth callback path. It now adopts the winning
  row, routed through the same verified-email gate so it can't become a way to link
  an unverified address to an existing account.
- `charter resources delete --purge` became a no-op once delete always drops the
  table, but still reported "and purged its data table".

### Upgrading

- **`COOKIE_SIGNING_KEY` is now required when `APP_ENV` is `production`/`prod`**, and
  must be at least 64 bytes. Previously an unset key silently became a random
  per-process value; now the server refuses to start. Generate one with
  `openssl rand -base64 64`.
- **`CHARTER_MCP_ROLE` must be set** for the MCP `get_record`/`list_records` tools to
  return anything.
- **The `metadata_accounts` unique index requires a dedupe first.** A database
  holding duplicate `(provider_id, account_id)` rows cannot build the index until
  those are resolved by hand.
- **Deleting a resource now drops its data table.** This is irreversible.
- **`charter dev` binds `127.0.0.1`** and refuses to start against a database that
  already has admins unless `--dangerously-allow-existing-admins` is passed.
- Default password minimum is 12; existing passwords keep working.
- New optional `CHARTER_STATEMENT_TIMEOUT_MS`. See `.env.example` for all of these.
