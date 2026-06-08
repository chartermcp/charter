# Deploying `crates/worker` to Cloudflare Workers

> Status: **does not deploy yet.** The worker crate is a thin shim over the native
> application stack and has never been compiled to `wasm32-unknown-unknown`. This
> document explains why, with evidence, and lays out the options to fix it.

## TL;DR

- The screening checklist (8 `rg` commands) **passes** for the worker — but only because
  it greps *first-party* source. Every hit is in the native CLI (`src/…`), the test crate
  (`tests/…`), or `crates/config` (which the worker does not depend on).
- The checklist is **necessary but not sufficient.** The blockers that actually stop a
  Workers deploy are **transitive dependencies** that fail to compile or run on
  `wasm32-unknown-unknown`. A grep over our own code can't see them.
- The central blocker is **`sqlx` Postgres over a native tokio/`mio` TCP socket**
  (`db`/`kernel`). It cannot compile for wasm, and even if it did, Workers cannot open a
  raw tokio socket. The supported Rust-on-Workers path to Postgres is
  **Hyperdrive + `tokio-postgres` over `worker::Socket`** — not sqlx.
- Secondary blockers: `getrandom` needs a JS backend; `tokio` `net`/`rt-multi-thread`
  must be gated off; `opentelemetry-otlp`/`tonic` is compiled in (even though export is
  disabled at runtime); `reqwest` TLS and `chrono` `clock` need wasm-specific features.
- There is **no `[profile.release]`** anywhere, so even a successful build risks blowing
  the Cloudflare bundle limit (**3 MiB compressed on Free, 10 MiB on Paid**).

---

## 1. The checklist, annotated

The supplied commands and what they actually turn up in this repo:

| # | Pattern | Where it matches | In the worker's build? |
|---|---------|------------------|------------------------|
| 1 | `std::fs\|tokio::fs\|File::\|OpenOptions::` | `src/export.rs`, `src/init.rs`, `src/env.rs` (native CLI); `crates/config/src/lib.rs:71` | **No** — CLI + `config` (not a worker dep) |
| 2 | `TcpListener\|TcpStream\|UdpSocket\|tokio::net` | `src/serve.rs:132` (native CLI); `tests/src/lib.rs:27,120` | **No** — CLI + tests |
| 3 | `std::process\|Command::` | `src/init.rs:4,71`; `src/serve.rs:2,217` | **No** — CLI only |
| 4 | `std::thread\|rayon\|crossbeam` | `Cargo.lock` only (transitive names, no call sites) | **No** |
| 5 | `#\[tokio::main\]\|Runtime::new` | `src/main.rs:104` | **No** — CLI entrypoint |
| 6 | `axum::serve\|hyper::Server\|TcpListener::bind` | `src/serve.rs:132`; `tests/src/lib.rs:169` | **No** — CLI + tests |
| 7 | `postgres://\|mysql://\|redis://` | `tests/…`, `crates/setup/src/lib.rs:192` (inside `#[cfg(test)]`), `.devcontainer/*` | **No** — test/dev only |
| 8 | `thread::sleep\|block_on` | no source matches | **No** |

**Conclusion:** the worker's own first-party code is clean. The checklist gives a green
light, but it is a *source-level* screen. The Workers compiler/linker must still build
**every transitive dependency** for `wasm32-unknown-unknown`, and that is where this
crate breaks. Treat the checklist as a smoke test, not a deploy gate; the real gate is
`cargo build --target wasm32-unknown-unknown` (see §6 Phase 0).

### What the worker actually compiles

`crates/worker/Cargo.toml` → `crate-type = ["cdylib"]`, `worker = 0.8.3` (`http`,
`axum`), depending on `api`, `db`, `auth`, `otel`. Transitive first-party closure:
`kernel`, `fields`, `ledger`, `queue`, `csv_import`, `openapi`, `setup`, `validation`.
The `#[event(fetch)]` handler (`crates/worker/src/lib.rs`) calls
`db::connect_from_env()` and then `api::router(app_state)` — i.e. it reuses the **native**
stack unchanged. `wrangler.toml` builds via `worker-build --release` with
`compatibility_flags = ["nodejs_compat"]`. `crates/worker/build/` is empty — **no wasm
has ever been produced.**

---

## 2. Blockers

Severity: **CRITICAL** = build fails or cannot run on Workers; **MODERATE** = compiles
with the right feature flags but currently misconfigured.

### B1 — `sqlx` Postgres on a native tokio/`mio` socket — CRITICAL (the central issue)
- Evidence: `crates/kernel/Cargo.toml` →
  `sqlx 0.9 { default-features = false, features = ["runtime-tokio", "postgres", …] }`;
  `kernel::connect_from_env()` at `crates/kernel/src/lib.rs:93-102` does
  `PgPoolOptions::new().max_connections(n).connect(&url).await`. Re-exported as
  `db::connect_from_env` and called directly in `crates/worker/src/lib.rs`.
- Why it fails: sqlx-postgres opens and manages its own TCP connection through tokio's
  network stack (`mio` / `socket2`). **`mio` does not compile for
  `wasm32-unknown-unknown`.** Even if it did, the Workers isolate has no raw tokio socket
  — outbound TCP is only available through the runtime's Socket API (`connect()` /
  `worker::Socket`), which sqlx does not speak.
- Blast radius: every db-backed crate inherits this — `api`, `auth`, `fields`, `ledger`,
  `queue`, `csv_import`, `setup`.
- Fix: replace sqlx in the wasm build with **`tokio-postgres` driven over
  `worker::Socket`** and fronted by **Hyperdrive** (see Option A). There is no
  feature-flag shortcut; this is a driver/transport change.

### B2 — `tokio` `net` / `rt-multi-thread` / `signal` (+ `mio`, `socket2`) — CRITICAL
- Evidence: workspace root `Cargo.toml` enables `tokio` with
  `["macros", "rt-multi-thread", "signal"]`; sqlx pulls `tokio` `net`.
- Why it fails: `mio`/`socket2` and the multi-thread runtime/`signal` handling are
  native-only. On wasm, tokio must run with `net` **off** and only a current-thread
  executor (the `worker` runtime drives futures itself).
- Fix: ensure no wasm-side crate enables tokio `net`/`rt-multi-thread`; gate those to
  `cfg(not(target_arch = "wasm32"))`. Largely falls out of fixing B1 (sqlx is what drags
  in tokio-net here).

### B3 — `getrandom` has no wasm backend — CRITICAL (latent)
- _Latent: the Phase 0 build halts at B1/B2 (`mio`) before reaching this; confirmed by the
  dependency graph + Cloudflare docs, will surface once the data layer is fixed._
- Why it fails: on `wasm32-unknown-unknown` the bare target has no OS RNG, so `getrandom`
  emits a `compile_error!` unless a JS backend is explicitly opted in. Workers exposes
  `crypto.getRandomValues`, so it works — but you must opt in, **and the opt-in differs by
  major version.**
- Evidence — **three** `getrandom` majors coexist (`cargo tree -i getrandom`), each riding
  a different `rand` lineage:

  | version | pulled in by | survives our other fixes? |
  |---------|--------------|---------------------------|
  | `0.4.2` | `rand 0.10` → `sqlx-postgres` | **No** — disappears when B1 replaces sqlx |
  | `0.3.4` | `rand 0.9` → `opentelemetry_sdk` | **No** — disappears when B4 gates otel-sdk out |
  | `0.2.17` | `rand_core 0.6` → `argon2`/`password-hash`, and `rand 0.8` → `cookie` → `axum-extra` (signed cookies), both in `auth` | **Yes** — remains regardless |

- Fix (mechanism is version-specific — per crates.io, "enable the `wasm_js` crate feature"):
  - **0.2.x** → enable the **`js`** feature. Add `getrandom = { version = "0.2", features = ["js"] }`
    as a direct dependency of a wasm-built crate (e.g. `auth`/`worker`) so feature
    unification turns it on. No cfg flag.
  - **0.3.x / 0.4.x** → enable the **`wasm_js`** feature **and** set the backend cfg in
    `.cargo/config.toml`:
    ```toml
    [target.wasm32-unknown-unknown]
    rustflags = ['--cfg', 'getrandom_backend="wasm_js"']
    ```
- Net action: **if you do B1 (drop sqlx) and B4 (gate otel) first, only `getrandom 0.2`'s
  `js` feature is strictly required** — the 0.3/0.4 consumers leave with their parents. If
  any sqlx- or otel-sdk-bearing code stays in a wasm path, add the `wasm_js` + cfg as well.

### B4 — `opentelemetry-otlp` / `tonic` compiled into the wasm — CRITICAL (latent)
- _Latent: not yet reached by the compiler (build dies at B1/B2 first); will block once
  the data layer is fixed._
- Evidence: `crates/otel/Cargo.toml` →
  `opentelemetry-otlp 0.32 { default-features = false, features = ["grpc-tonic", …] }`
  and `opentelemetry_sdk { features = ["rt-tokio", …] }`. The worker's `fetch` handler
  builds an OTel handle with `.disable_metrics().disable_logs()`.
- Why it fails: disabling export at **runtime** does not remove the dependency from the
  **build**. `grpc-tonic` pulls `tonic`'s transport → `hyper` + tokio-net + `h2` +
  `socket2`, none of which compile for wasm.
- Fix: feature-gate the OTLP/tonic exporter out of the wasm build (e.g. a `wasm` feature
  on the `otel` crate that drops `opentelemetry-otlp` and `rt-tokio`, leaving only the
  in-memory metric/trace types the worker uses).

### B5 — `reqwest` TLS backend — MODERATE
- Evidence: `crates/auth/Cargo.toml` →
  `reqwest 0.12 { default-features = false, features = ["json", "rustls-tls"] }` for
  OAuth token exchange / userinfo.
- Why it's a problem: per Cloudflare's Rust guide, `reqwest` on wasm auto-hooks the JS
  `fetch` API and **ignores** the TLS backend, but keeping `rustls-tls` can still drag in
  `ring`/native code paths that don't build for wasm.
- Fix: drop the TLS feature for the wasm target (rely on fetch), or call
  `worker::Fetch`/`worker::Fetch::Request` directly in the worker build.

### B6 — `chrono` `clock` (system time) — MODERATE
- Evidence: `crates/auth/Cargo.toml` → `chrono { features = ["clock", "serde"] }`.
- Why it's a problem: `clock` reads the system clock, which is not available the same way
  on wasm; per CF docs the `time` crate similarly needs `wasm-bindgen`. `Utc::now()` will
  not behave without the wasm shim.
- Fix: enable `chrono`'s `wasmbind` feature for the wasm target (or source time from
  `worker::Date` and drop `clock` on wasm).

---

## 3. WASM bundle size

- **No `[profile.release]`** exists in the workspace root `Cargo.toml` or
  `crates/worker/Cargo.toml`, so the build uses Cargo defaults: `opt-level = 3`,
  `lto = off`, `codegen-units = 256`, `strip = off`, `panic = "unwind"`.
- With `axum` + `sqlx`/replacement driver + `argon2` + (currently) OTel/tonic +
  `reqwest` linked in, an unoptimized Rust wasm binary is easily several MB.
- **Cloudflare limit (compressed):** **3 MiB on the Free plan, 10 MiB on Paid.** Deploy
  is rejected above the limit.
- Recommended profile (CF Rust guide + size tuning):

  ```toml
  # workspace root Cargo.toml
  [profile.release]
  opt-level = "s"     # or "z" — optimise for size
  lto = true
  codegen-units = 1
  strip = true
  panic = "abort"
  ```

  `worker-build --release` additionally runs `wasm-opt`. Measure after a successful build:

  ```sh
  ls -la crates/worker/build/worker/*.wasm
  gzip -c crates/worker/build/worker/*.wasm | wc -c   # compare to 3 MiB / 10 MiB
  ```

---

## 4. Why this happens — architectural framing

The product is a **native axum server**: `src/serve.rs` binds a `TcpListener` and calls
`axum::serve`, `src/main.rs` is `#[tokio::main]`, the data layer is a long-lived `sqlx`
pool, observability ships over OTLP gRPC, and tests spin up Postgres via docker. The
`crates/worker` shim wraps that *same* stack and assumes it will cross-compile to wasm
unchanged. It won't: the Workers isolate is a V8 sandbox with no filesystem, no raw
sockets, no OS threads, and no native tokio runtime. The fix is not a flag — it is
choosing how (and whether) the data layer runs at the edge.

---

## 5. Options

### Option A — Port the data layer to Workers-native Postgres  *(recommended if edge deploy is a real goal)*
- Bind **Hyperdrive** in `wrangler.toml`:
  ```toml
  [[hyperdrive]]
  binding = "HYPERDRIVE"
  id = "<hyperdrive-id>"
  ```
- Connect with **`tokio-postgres` over `worker::Socket`** instead of sqlx:
  ```rust
  let socket = Socket::builder().connect(host, 5432)?;          // CF TCP Socket API
  let (client, connection) = config.connect_raw(socket, NoTls).await?;  // PG protocol over the socket
  ```
- Apply B2–B6 wasm gating (getrandom JS backend, tokio `net` off, otel exporter gated
  out, reqwest TLS dropped / `worker::Fetch`, chrono `wasmbind`).
- Caveats to budget for:
  - sqlx → tokio-postgres is a **query-layer rewrite** in `kernel` and ripples through
    every db-backed crate (different API, no compile-time `query!` macros against a live
    DB the same way).
  - Connection model changes: Workers are short-lived; expect connect-per-request /
    per-isolate rather than a long-lived pool. (The worker already seeds `SetupState` as
    not-ready per cold start, acknowledging this.)
  - Pooler limitations: connection poolers don't support prepared statements, so the
    community path uses the **`devsnek/rust-postgres` `unnamed-statement` fork**
    (`features = ["js"]`); Hyperdrive prepared-statement support requires caching enabled.
- Effort: **high.** This is the only path that actually runs the DB-backed API on Workers.

### Option B — Keep the native server; don't run the DB API on Workers  *(lowest risk)*
- Deploy the existing axum server (`src/serve.rs`) on a container host (Fly / Render /
  Cloud Run / Kubernetes). Use a Worker, if at all, only for stateless edge logic
  (routing, caching, auth pre-checks) that proxies back to the origin — or drop
  `crates/worker` until there's a concrete edge requirement.
- Effort: **low.** No data-layer rewrite; keeps sqlx, OTLP, and the pooled model intact.

### Option C — Switch the worker's database backend
- Re-target the worker at a Workers-native data store: **D1** (SQLite) or a
  **Postgres-over-HTTP** service (Neon serverless driver / PostgREST) called via fetch.
- Still a query-layer rewrite, and D1 is a different database (SQLite semantics, separate
  data store) — only sensible if the edge workload can use a different/secondary store.
- Effort: **high**, and changes data semantics.

**Recommendation:** if the goal is genuinely "serve this API from Workers," do **Option
A** and budget for the kernel rewrite + Hyperdrive. If the goal is just "ship it," **Option
B** keeps the proven native stack and avoids the rewrite; revisit A when there's a clear
latency/edge reason.

---

## 6. Phased remediation checklist

Ordered smallest-first so each phase yields a sharper compile error than the last.

- [x] **Phase 0 — Verify (ground truth).** Build run; **first error is `mio`** — confirms
      B1/B2. Full result in §7.
- [ ] **Phase 1 — Build-config quick-wins.** Add `[profile.release]` (§3); add the
      `getrandom` JS backend (B3); make sure no wasm-side crate enables tokio
      `net`/`rt-multi-thread` (B2).
- [ ] **Phase 2 — Observability.** Feature-gate `opentelemetry-otlp`/`tonic` and
      `rt-tokio` out of the wasm build of `otel` (B4); gate `reqwest` TLS (B5) and `chrono`
      `clock`→`wasmbind` (B6).
- [ ] **Phase 3 — Data layer (the big one).** Execute the chosen Option (A recommended):
      Hyperdrive binding + `tokio-postgres` over `worker::Socket`, rewriting
      `kernel::connect_from_env` and the query layer (B1).
      - **Done — storage half:** `crates/db` now exposes a `Database` port with two
        feature-selected backends: `Postgres` (sqlx, default) and `Cloudflare`
        (`tokio-postgres` over `worker::Socket` + `worker::postgres_tls::PassthroughTls`).
        `cargo build -p db --no-default-features --features cloudflare --target
        wasm32-unknown-unknown` builds with **no `mio`/`sqlx`** in the graph (verified
        via `cargo tree`). The connection string is supplied by the caller (the
        `worker` crate resolves it from a Hyperdrive binding and passes it to
        `db::Cloudflare::connect`).
      - **Remaining:** `kernel`, `auth`, `queue`, `ledger`, `fields`, and `otel` are
        still sqlx-bound, so the full `worker` crate (which pulls them transitively)
        does not yet compile to wasm. Wire `worker` to construct `db::Cloudflare`
        (with `db`'s `cloudflare` feature, **not** `sqlx`) once those are gated
        (B1 remainder + B2/B4–B6).
- [ ] **Phase 4 — Size + deploy.** Build, then `gzip -c …/*.wasm | wc -c` vs 3/10 MiB;
      `wrangler deploy`.

---

## 7. Empirical build result

Phase 0 was run: `cargo build -p snaapi-worker --target wasm32-unknown-unknown --release`.
**The build fails.** The first hard error is `mio`, confirming B1/B2:

```
   Compiling mio v1.2.0
error: This wasm target is unsupported by mio. If using Tokio, disable the net feature.
  --> mio-1.2.0/src/lib.rs:44:1
   |
44 | compile_error!("This wasm target is unsupported by mio. ...");
...
error: could not compile `mio` (lib) due to 48 previous errors
warning: build failed, waiting for other jobs to finish...
```

Dependency path that drags `mio` in (`cargo tree -i mio --target wasm32-unknown-unknown
-p snaapi-worker`):

```
mio v1.2.0
└── tokio v1.52.3
    ├── sqlx-core v0.9.0  ──►  sqlx ──► db / kernel / fields / ledger / queue / setup
    │                                    └─► api / auth ──► snaapi-worker
    └── tokio-stream ──► sqlx-core
```

So `sqlx`'s `runtime-tokio` pulls `tokio` with the `net` feature, which pulls `mio`,
which refuses to build for wasm — exactly B1. The compile **halts here**, so the latent
blockers B3 (`getrandom`) and B4 (`otlp`/`tonic`) are not yet emitted by the compiler;
they will surface once the data layer (B1) is resolved.

> **Gotcha for re-runners:** if you wrap the build in `cargo build … | tee log`, the
> shell's exit status reflects `tee` (0), **not** cargo. Check the log for
> `could not compile` / `build failed`, or run `cargo build` without a pipe.

**Bottom line:** the worker does not currently compile to `wasm32-unknown-unknown`, let
alone deploy. The `mio`/`sqlx` failure is the wall; clearing it requires the data-layer
change in §5 Option A (or choosing Option B/C).

---

## References

- Cloudflare — Rust Workers: <https://developers.cloudflare.com/workers/languages/rust/>
- Cloudflare — Supported crates (getrandom/tokio/`tokio-postgres`/`time`/`reqwest`):
  <https://developers.cloudflare.com/workers/languages/rust/crates/>
- Cloudflare — Workers limits (bundle size): <https://developers.cloudflare.com/workers/platform/limits/>
- Hyperdrive + `tokio-postgres` over `worker::Socket` (KianNH):
  <https://kian.org.uk/using-cloudflare-hyperdrive-with-tokio-postgres-in-workers/> ·
  <https://github.com/KianNH/cloudflare-worker-hyperdrive-tokio-postgres>
- workers-rs `mio`/`getrandom` feature-conflict issue:
  <https://github.com/cloudflare/workers-rs/issues/736>
