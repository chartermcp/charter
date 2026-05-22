# Deno → Rust Migration Plan (Snaapi)

## Context

Snaapi today is a ~42 kLOC Deno/TypeScript backend (161 files) built on Hono, Better Auth, `pg`, and Valibot, distributed as a `deno compile` static binary in a distroless image. The motivation to move to Rust is twofold: (1) recurring npm supply-chain exposure (e.g. `xlsx`/SheetJS CVEs, Better Auth's transitive npm graph) and (2) access to the broader Rust ecosystem for long-term ownership of security-sensitive subsystems (auth, OIDC, webhooks). The user has chosen a **big-bang full rewrite** on this branch (`claude/deno-rust-migration-178ZD`) that produces a feature-complete Rust binary, then a single coordinated cutover.

The outcome we are designing toward: a single static Rust binary that preserves the existing Postgres schema in-place, keeps strict wire-level HTTP API compatibility with current clients (routes, response envelopes, webhook signing headers, OAuth/OIDC endpoints), reuses today's compose/distroless deployment topology, and replaces every npm dependency with a Rust crate (or a tiny piece of custom code where no good crate exists).

Constraints already confirmed with the user:
- **Strategy**: big-bang rewrite on a parallel branch; cutover after parity.
- **Web framework**: Axum.
- **Auth**: built in-Rust (no external IdP, no Better Auth sidecar).
- **Postgres**: existing tables and rows preserved; only additive migrations.
- **HTTP API**: strict wire compat with today's routes/responses.
- **Server-rendered UI**: Maud (compile-time HTML macros) — closest match to current `hono/jsx` ergonomic. (User selected Askama; Plan agent recommended Maud because templates live inline with handlers like JSX. **Open for revisit** — see Open Questions.)

## Target Rust Stack

| Slot | Crate | Notes |
|---|---|---|
| HTTP server | `axum` 0.7 + `tower`/`tower-http` | `CorsLayer`, `RequestBodyLimitLayer`, `TraceLayer`, `TimeoutLayer`; small custom `Layer` for the secure-headers superset. |
| Cookies / extractors | `axum-extra` (`SignedCookieJar`) | Replicates Better Auth's httpOnly signed session cookies. |
| Postgres | `sqlx` 0.8 (`postgres`, `runtime-tokio-rustls`, `uuid`, `json`, `migrate`) | Pool + compile-time-checked queries; thin custom `QueryBuilder` mirroring `src/db/database.ts` (fluent API, `sn_*` table prefix, FNV-1a hash for long names). |
| Migrations | `sqlx::migrate!` macro | Embedded versioned migrations; `/v1/_migrate` invokes the runtime migrator. |
| Schema validation | `garde` 0.22 | Derive + custom validators, async context, structured error trees that map to `ApiError`. |
| OpenAPI doc | `utoipa` + `utoipa-axum` | Static routes via `#[utoipa::path]`; **dynamic resources** require a runtime `schemars::Schema` builder driven by `_fields` rows (~500 LOC; ref impl: `src/api/validator.ts`, `src/api/inputs.ts`). |
| JSON Schema (runtime) | `schemars` 0.8 | Used both for `utoipa` and for the runtime schema builder for dynamic resources. |
| Password hashing | `argon2` (Argon2id, m=19456 KiB, t=2, p=1) + `rand_core::OsRng` | OWASP-recommended params. |
| JWT (HS/RS) | `jsonwebtoken` 9 | Session/API-key JWTs. |
| JWT (EdDSA + JWKS) | `jose-jwt` (RustCrypto/JOSE) + `moka` cache | Verifies bearer JWTs from the console JWKS at `SNAAPI_CONSOLE_URL` (today's `src/api/install_jwt.ts`). |
| OIDC provider (we **are** the OP) | **Custom** on top of `jsonwebtoken` + `jose-jwt` + hand-rolled PKCE (`sha2` + `base64`) | No drop-in crate. Replaces Better Auth's `mcp` plugin: `/oauth/register` (RFC 7591), `/oauth/authorize`, `/oauth/token`, `/oauth/userinfo`, JWKS, audience binding (US-006). Largest custom build (~1.5–2.5 kLOC). |
| OAuth2 client (social) | `oauth2` 4.4 + `reqwest` | Google + GitHub authorization code flow with PKCE + state. |
| HMAC / signatures | `hmac` 0.12 + `sha2` 0.10 + `subtle::ConstantTimeEq` | Constant-time `v0=<hex>` verification for `X-Snaapi-Signature-256`. |
| Outbound HTTP | `reqwest` (rustls) + `eventsource-stream` / `reqwest-eventsource` | Used by webhooks, OAuth, AI providers. |
| SSRF guard | `std::net::IpAddr::is_private/loopback/...` + `ipnetwork` + `hickory-resolver` | Port of `src/security/ssrf.ts`; resolve and check before dispatch. |
| Background worker | **Custom polling worker** on Postgres `_events` with `FOR UPDATE SKIP LOCKED` | Mirrors `src/worker.ts` (1 s tick, batch 10, concurrency 5). Reject `apalis`/`pgmq`/`sqlxmq` — they require schema/extension changes that violate the preserve-schema constraint. |
| Glob routing | `globset` 0.4 | Per-webhook/job event-pattern set, compiled once. |
| MCP server | `rmcp` (official `modelcontextprotocol/rust-sdk`) | **Spike in Phase 1** to confirm: Streamable HTTP transport, runtime tool registry (not just derive-macro tools), bearer auth left to surrounding Axum middleware. Fallback: hand-rolled JSON-RPC over Axum SSE (~500 LOC). |
| SSE | `axum::response::sse::Sse` + `tokio::sync::broadcast` + `tokio_stream::wrappers::BroadcastStream` | Per-resource broadcast channels with per-connection bounded `mpsc` for backpressure (drop-oldest or drop-connection — never unbounded). |
| AI: OpenAI | `async-openai` 0.27 | Mature, streaming via `tokio_stream::Stream`. |
| AI: Anthropic | **Custom** `reqwest` + `eventsource-stream` | Full SSE event taxonomy; ~300 LOC. |
| AI: Gemini | **Custom** `reqwest` against v1beta | Existing Rust crates are sparse/stale. |
| Excel / CSV | `calamine` 0.26 (read), `csv` 1.3 | Drops the `xlsx`/SheetJS CVE surface. |
| GraphQL SDL | `apollo-parser` + `apollo-compiler` | Diagnostics-first SDL tooling (vs. `async-graphql-parser` which is runtime-execution-focused). |
| OpenAPI import | `oas3` 0.16 | 3.0 + 3.1 typed model with reference resolution. |
| Server-side HTML | `maud` 0.26 (Plan agent recommendation — **revisit**, user chose Askama) | Compile-time HTML macros, inline-with-handlers JSX-like ergonomic. |
| Static assets | `rust-embed` | Self-host Tailwind+DaisyUI; remove CDN dependency and the `cdn.jsdelivr.net` CSP exception. |
| Observability | `tracing` + `tracing-subscriber` + `tracing-opentelemetry` + `opentelemetry` + `opentelemetry-otlp` + `opentelemetry_sdk` | Replaces `src/telemetry.ts` and `src/logging.ts`. Counters/histograms via `opentelemetry::metrics::Meter`. |
| Config | `figment` 0.10 + `dotenvy` | Layered env-first config into a typed `Config` struct. |
| Errors | `thiserror` per-subsystem error enums + a single `ApiError` implementing `IntoResponse` | `anyhow` only at startup. Replaces `src/result.ts`. |
| Rate limiting | `tower_governor` 0.4 | In-memory token bucket; two layers for `/api/auth/*` (20/min) and `/v1/_setup` + `/v1/_migrate` (5/15 min). |
| In-process cache | `moka` 0.12 (`max_capacity(10_000)`, `time_to_live(60s)`) | Direct replacement for the LRU+TTL in `src/middleware/authentication.ts`. |
| Container | `cargo-chef` multi-stage → `gcr.io/distroless/cc-debian12:nonroot` | Add `/healthz` + `/readyz` so the Dockerfile can finally have a `HEALTHCHECK`. |

## Phased Internal Milestones (single big-bang branch)

Each phase ends with `cargo test`, `cargo clippy -- -D warnings`, and a green CI run against Postgres 17. The branch does not cut over until Phase 8 completes.

1. **Skeleton & plumbing** — Axum bind, `figment` config, `tracing` + OTLP, `sqlx` pool, embedded migrations runner, `/healthz` + `/readyz`, `cargo-chef` Dockerfile, CI matrix. **Also spike `rmcp` here** to de-risk Phase 8 early. Exit: container builds, runs on existing compose stack, traces appear in Tempo.
2. **Database + Registry + DDL generator** — Port `src/db/database.ts` (QueryBuilder, `sn_*` naming, FNV-1a) and `src/registry/` (entity tables `_resources`/`_fields`/`_roles`/`_resource_permissions`, YAML import/export, `createResourceTable` DDL). Exit: registry test suite passes; YAML round-trip is byte-identical.
3. **Auth core** *(highest risk for data-migration parity)* — Port Better Auth's schema **column-for-column** (`_user`, `_session`, `_account`, `_apiKey`, `_verification`, `_oauthApplication`, `_oauthAccessToken`, `_oauthConsent`). argon2id passwords, signed cookie sessions, API key creation/hash/verify with `moka` cache, bearer + cookie middleware. Add a `schema_compat_test.rs` that diffs Rust migrations against a fresh Better Auth migration. Exit: e2e signup → login → API-key → bearer call passes.
4. **Resource CRUD + validation + OpenAPI** — 4-level RBAC (role → resource → field → row), all 17 constraint operators incl. `_and`/`_or`/`_not` recursion and bounded-depth regex (`regex` crate + `RegexBuilder::size_limit`), JWT-claim field auto-injection, JSON:API output, runtime `schemars::Schema` builder, `utoipa` for static routes merged with runtime-built doc for dynamic resources. Exit: existing `tests/integration` CRUD pass; OpenAPI JSON byte-identical for fixtures.
5. **Events + SSE + worker + webhooks** — `_events` writer, broadcaster with per-resource `tokio::sync::broadcast` channels and per-connection bounded `mpsc` for backpressure, polling worker with `FOR UPDATE SKIP LOCKED`, `JobRegistry` glob routing, `webhookDeliveryProcessor`, HMAC-SHA256 signing, SSRF guard with DNS resolution, retry with exponential backoff (5 attempts / 2× / 5 min cap), truncated delivery bodies (1 MB req / 64 KB resp). Exit: event → signed webhook within ~2 s, signature verifies, retry on 500, SSRF blocks `169.254.169.254`.
6. **OIDC provider + OAuth client + console JWT** *(largest custom build)* — Custom OP: discovery, JWKS, RFC 7591 dynamic client registration, PKCE S256, audience-bound access tokens (US-006), `/mcp/token` parity. Social login via `oauth2` (Google, GitHub). Console JWT verification with `jose-jwt` + JWKS cache for `/v1/_setup` and `/v1/_migrate`. Exit: Claude.ai completes dynamic client registration and walks PKCE through to a successful `/mcp` tool call; console-minted EdDSA JWT accepted, forgeries rejected.
7. **AI providers + conversations + ask** — Normalized `StreamChunk` stream (`text` / `tool_use_start` / `tool_use_input_delta` / `tool_use_end` / `stop`) across Anthropic, OpenAI, Gemini. `/v1/_ask` SSE, `/v1/_conversations` CRUD, `/v1/_generate`. Cancellation propagates to upstream provider. Exit: streaming round-trip on all three providers; tool-use normalized.
8. **MCP + importers + UI + cutover** — `rmcp` integration with per-request server construction (or fallback hand-rolled JSON-RPC), `calamine`/`csv`/`apollo-parser`/`oas3` importers, server-rendered auth + docs UI in the chosen template engine, self-hosted Tailwind+DaisyUI via `rust-embed` (drops the `cdn.jsdelivr.net` CSP exception). Blue/green deploy, DNS swap. Exit: full integration suite green; `examples/snaapi-homes` runs unchanged; image < 80 MB; cold-start < 150 ms.

## Critical Files (Deno reference for porting)

- `cli.ts` and `src/api/api.ts` — canonical route map and middleware order; the cutover checklist.
- `src/db/database.ts` and `src/db/adapter.ts` — QueryBuilder, `sn_*` naming, FNV-1a hash, DDL generator (Phase 2 reference).
- `src/registry/` — resource/field/role registry, YAML import/export (Phase 2).
- `src/betterauth/auth.ts` + `src/betterauth/plugin.ts` + `src/betterauth/plugins/{mcpAudience,userInvitations}` — auth plugin composition, the exact spec for Phases 3 and 6.
- `src/middleware/authentication.ts` + `resource_authorization.ts` — bearer/cookie extraction, in-process cache, RBAC enforcement (Phases 3 & 4).
- `src/api/inputs.ts` + `src/api/validator.ts` — Valibot schemas; reference for the runtime `schemars::Schema` builder (Phase 4).
- `src/webhooks/registry.ts` + `src/security/ssrf.ts` + `src/jobs/processors/webhook_delivery.ts` — HMAC signing, retry semantics, SSRF guard, body truncation (Phase 5).
- `src/events.ts` + `src/worker.ts` + `src/jobs/registry.ts` — event writer, broadcaster, polling worker, glob routing (Phase 5).
- `src/api/install_jwt.ts` — console JWKS verification (Phase 6).
- `src/mcp/server.ts` + `src/mcp/handler.ts` + `src/mcp/tools_resources.ts` — per-request server construction, principal handling, dynamic tools (Phase 8).
- `lib/llm.ts` + `src/api/handlers_ask.ts` — multi-provider streaming abstraction (Phase 7).

## What NOT to Migrate

- **`xlsx` / SheetJS** — replaced by `calamine`; drops known CVEs.
- **CDN-loaded Tailwind+DaisyUI** — self-host via `rust-embed`; tighten CSP, removes the `cdn.jsdelivr.net` exception, makes the single binary truly self-contained. Consider a hand-written ~5 KB CSS instead of DaisyUI for the ~6 server-rendered pages.
- **`src/result.ts`** — Rust has `Result<T, E>` natively.
- **`src/linter/snaapi.ts`** — replace with `clippy` config; add 1–2 custom `dylint` lints only if a rule is load-bearing.
- **Per-request `McpServer` rebuild as a literal pattern** — keep the *behavior* but cache the server and invalidate on registry mutation. Free perf win.
- **Hono's full `secureHeaders` default set** — audit what we actually need and ship a tighter custom `Layer`.
- **Deno Deploy analytics** — replaced by OTLP metrics directly.
- **Better Auth flows not in active use** (e.g. phone, 2FA if unused) — port only what is exercised.

## Top Risks

1. **OIDC provider has no off-the-shelf Rust crate.** RFC 7591 dynamic client registration + PKCE S256 + audience binding + Better Auth-compatible token shapes = ~1.5–2.5 kLOC of custom code. Highest single source of schedule risk.
2. **Better Auth schema parity** for zero-downtime cutover. Any column drift breaks live data migration. Mitigation: `schema_compat_test.rs` diffing Rust migrations against a fresh Better Auth migration.
3. **`rmcp` maturity** for per-request server construction is unknown. Spike in Phase 1; fallback is a hand-rolled JSON-RPC handler.
4. **Dynamic JSON Schema from runtime field rows.** `schemars`/`garde` are derive-first. Build a runtime schema constructor mirroring `src/api/validator.ts` (~500 LOC).
5. **`tower_governor` is in-memory only.** Documented limitation; matches today's Hono behavior. Revisit if we ever scale horizontally.
6. **SSE backpressure** must use bounded `mpsc` per connection with explicit drop policy. Never unbounded.
7. **17-operator constraint evaluator** including recursive `_and`/`_or`/`_not` and regex variants requires bounded depth + `RegexBuilder::size_limit` to avoid ReDoS.
8. **JSX → Maud (or Askama) port** is manual UI work; do read-only docs UI first, auth UI last.

## Verification

End-to-end, the Rust build is "done" when these all pass against the same Postgres 17 + LGTM compose stack used today:

1. `cargo test --workspace` — all unit + integration tests green (target ≥ current 62 % coverage).
2. `cargo clippy --workspace -- -D warnings` — zero warnings.
3. **Schema parity test** — `schema_compat_test.rs` asserts every Better Auth column matches the live production schema column-for-column.
4. **Wire-compat test** — replay a captured corpus of production HTTP requests through both the Deno binary and the Rust binary; diff status codes, headers (incl. `X-Snaapi-Signature-256`), and JSON envelopes byte-for-byte (modulo timestamps and IDs).
5. **MCP integration** — Claude.ai connector completes dynamic client registration, PKCE flow, lists tools from the live registry, and successfully calls a resource CRUD tool.
6. **Webhook integration** — emit an event, observe the signed delivery in `_webhook_deliveries`, verify the HMAC against a reference receiver, force a 500 and observe exponential-backoff retries, attempt a delivery to `http://127.0.0.1/` and observe SSRF rejection.
7. **AI provider sweep** — `/v1/_ask` streams successfully against all three providers; client disconnect propagates cancellation.
8. **Example app** — `examples/snaapi-homes` boots and runs against the Rust binary unmodified.
9. **Container** — image < 80 MB, cold-start < 150 ms, `/healthz` returns 200 within 1 s of `docker run`.
10. **Cutover dry-run** — blue/green deploy in staging; flip traffic; verify console UI and existing API keys keep working without reissue.

## Open Questions (pre-implementation)

- **Template engine**: user selected Askama; Plan agent recommended Maud because it preserves the JSX inline-with-handler pattern. Both are excellent — Askama wins if the team prefers separate `.html` files for designer hand-off; Maud wins if templates should live next to handlers. Decide before Phase 8 (low-risk to defer).
- **`tower_governor` horizontal scaling**: accept in-memory now, or pre-design a Redis-backed store for future multi-node deploys? Recommendation: defer; today's Hono rate limit is also single-node.
- **Static UI vs. server-rendered docs**: `utoipa-swagger-ui` ships a self-contained static doc viewer that could replace `/docs` and `/docs/:resource` entirely, removing two Maud/Askama templates. Worth deciding before Phase 8.