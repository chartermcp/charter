#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

mod context;
mod error;
mod handlers;
mod http;
pub mod jobs;
mod middleware;
mod router;
mod services;
mod state;

pub use error::ApiError;
pub use handlers::metadata::{
    disabled_from_env as metadata_disabled_from_env, router as metadata_router,
};
pub use handlers::openapi::{
    disabled_from_env as openapi_disabled_from_env, router as openapi_router,
};
pub use router::router;
pub use services::auth::config::AuthConfig;
pub use services::auth::oauth::{OAuthProviders, Provider, ProviderConfig};
pub use services::auth::tokens;
// The install config + install-state probe are owned by `server` (D2) and
// re-exported by `api` via `pub use server::{InstallConfig, is_installed}`.
pub use services::install::{InstallConfig, is_installed};
pub use state::{AppState, Backends};

use std::future::Future;
use std::net::SocketAddr;

use axum::Router;
use axum::middleware::from_fn_with_state;

/// The `/v1/metadata` registry CRUD (`resources`/`fields`/`permissions`/
/// `webhooks`), pre-gated with `require_setup` + `require_admin`.
///
/// [`metadata_router`] itself ships ungated (so `api` can layer its own guards);
/// this wraps it with the server's gates for the server binary + integration
/// tests to mount on top of [`router`]. Kept separate from `router` so
/// `--no-metadata` (and `CHARTER_DISABLE_METADATA`) can drop just this subtree.
pub fn registry_router(state: AppState) -> Router {
    handlers::metadata::router(state.clone())
        .layer(from_fn_with_state(
            state.clone(),
            middleware::require_setup::require_setup,
        ))
        .layer(from_fn_with_state(
            state,
            middleware::require_admin::require_admin,
        ))
}

/// Toggles for the optional sub-routers, set from the `serve` flags.
///
/// Each field is an enable switch; the matching env opt-out is honored on top
/// of it, so a feature is mounted only when the flag *and* the environment
/// allow it.
// One bool per optional sub-router; a state machine would be worse here.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// Mounts the `/docs` site. Cleared by `--no-docs`.
    pub docs_enabled: bool,
    /// Mounts `/openapi.json` and `/openapi.yaml`. Cleared by `--no-openapi`.
    pub openapi_enabled: bool,
    /// Mounts the `/v1/metadata` registry plane. Cleared by `--no-metadata`.
    pub metadata_enabled: bool,
    /// Mounts the `/mcp` mcp server. Cleared by `--no-mcp`.
    pub mcp_enabled: bool,
    /// Runs [`db::ensure_schema`] once, right after connecting, so a fresh
    /// database needs no separate `charter migrate` step. Cleared by
    /// `--no-schema-init` / `CHARTER_DISABLE_SCHEMA_INIT` — the opt-out for a
    /// deployment that migrates out-of-band and wants a missing table to fail
    /// loudly rather than be created on a process restart.
    pub schema_init_enabled: bool,
    /// Runs an embedded [`queue::Worker`] over [`jobs::QUEUES`] alongside the
    /// HTTP server, sharing its pool and its shutdown signal. Set by
    /// `--worker` on `serve`; always on under `charter dev`.
    pub worker_enabled: bool,
    /// In-flight job cap for the embedded worker. Ignored when
    /// `worker_enabled` is false.
    pub worker_concurrency: usize,
    /// Telemetry port, threaded onto `AppState` and the embedded worker.
    /// Public since `crates/cli` constructs `ServerOptions` directly.
    /// Defaults to [`otel::noop()`].
    pub telemetry: otel::Handle,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            docs_enabled: true,
            openapi_enabled: true,
            metadata_enabled: true,
            mcp_enabled: true,
            schema_init_enabled: true,
            worker_enabled: false,
            worker_concurrency: DEFAULT_WORKER_CONCURRENCY,
            telemetry: otel::noop(),
        }
    }
}

/// In-flight job cap for the embedded worker when nothing says otherwise.
/// Matches `queue::Worker`'s own default.
pub const DEFAULT_WORKER_CONCURRENCY: usize = 4;

pub struct Server {
    addr: SocketAddr,
    /// Postgres connection settings, from `DATABASE_URL` and
    /// `DATABASE_MAX_CONNECTIONS`. Resolved by the composition root and passed
    /// in rather than read from the environment here, so this crate stays free
    /// of environment lookups.
    db: db::ConnectOptions,
    workers: Option<usize>,
    /// Binary's `CARGO_PKG_VERSION`, shown in the docs header. Threaded from the
    /// composition root so the docs report the application version rather than
    /// this crate's own (or the `openapi` crate's) version.
    version: &'static str,
    options: ServerOptions,
}

impl Server {
    pub const fn new(
        addr: SocketAddr,
        db: db::ConnectOptions,
        workers: Option<usize>,
        version: &'static str,
        options: ServerOptions,
    ) -> Self {
        Self {
            addr,
            db,
            workers,
            version,
            options,
        }
    }

    /// Build the runtime and block the calling thread until the server shuts down.
    pub fn run(&self) -> std::io::Result<()> {
        // Default to the available parallelism, falling back to a single worker,
        // so an unset `CHARTER_HTTP_WORKERS` still scales with the host.
        let workers = self.workers.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
        });

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;

        rt.block_on(async {
            // Bind (and report the port) before connecting to the database, so the
            // address is visible immediately and port conflicts fail fast. Using
            // `local_addr` keeps an ephemeral port (`:0`) discoverable.
            let listener = tokio::net::TcpListener::bind(self.addr).await?;
            // An ordinary `tracing::info!`, not a stdout `println!`: the
            // composition root (`cli::run`, in the `cli` crate) installs a
            // stderr subscriber before any subcommand runs, and `Server::run`
            // is only ever reached through `serve` or `dev`, both of which go
            // through `cli::run` — so the subscriber is guaranteed installed
            // by the time this line executes. `info` is the default filter
            // floor, so `charter serve` still reports its bind address with
            // no flags, which is what diagnosing a port conflict depends on.
            tracing::info!("listening on http://{}", listener.local_addr()?);
            let state = AppState::connect(&self.db)
                .await
                .map_err(std::io::Error::other)?
                .with_telemetry(std::sync::Arc::clone(&self.options.telemetry));

            // Before any router is mounted: `require_setup` and the docs
            // renderer both query the registry on their first request, so the
            // schema has to exist by the time the listener is serving. The DDL
            // is `CREATE TABLE IF NOT EXISTS` throughout — re-running it on an
            // already-migrated database is a no-op.
            if self.options.schema_init_enabled {
                db::ensure_schema(&state.pool(), &[ledger::STATEMENTS])
                    .await
                    .map_err(std::io::Error::other)?;
            } else {
                tracing::info!("schema init disabled; assuming an already-migrated database");
            }

            let mut app = router(state.clone());
            // Mount the server-rendered docs site under `/docs`, unless disabled
            // via `--no-docs` or the `CHARTER_DISABLE_DOCS` env opt-out. It shares
            // the same database pool so the docs always reflect the live registry
            // schema.
            if self.options.docs_enabled && !docs::disabled_from_env() {
                app = app.merge(docs::router(state.db(), display_name(), self.version));
            }
            // The spec endpoints sit outside the auth/resource middleware (they
            // are merged after `router()` has layered them on), so probes and
            // client generators can read the schema without credentials.
            // Disabled by `--no-openapi` or `CHARTER_DISABLE_OPENAPI`.
            if self.options.openapi_enabled && !handlers::openapi::disabled_from_env() {
                app = app.merge(handlers::openapi::router(state.clone()));
            }

            // The registry plane. Controls access to the registry schema for
            // creating, reading, and updating registry records such as resources
            // fields, roles, and etc. Mounted pre-gated (`require_setup` +
            // `require_admin`) so the registry is closed pre-install and
            // admin-only afterwards, exactly like the `ledger` plane in
            // `router()`.
            if self.options.metadata_enabled && !handlers::metadata::disabled_from_env() {
                app = app.merge(registry_router(state.clone()));
            }

            // The mcp server. Controls access to the mcp protocol.
            if self.options.mcp_enabled && !mcp_server::disabled_from_env() {
                app = app.merge(mcp_server::DatabaseService::new(state.db()).to_http());
            }

            // Outermost, after every merge: the otel HTTP-instrumentation
            // layer has to see every route — including the docs/openapi/
            // registry/mcp subtrees and the router's own 404/405 fallbacks —
            // so it opens exactly one span per request no matter which
            // subtree served it.
            let app = otel::instrument(app, state.telemetry());

            // One signal, two listeners. `shutdown_signal()` still resolves
            // exactly once, at the moment it always did; the `watch` channel
            // only lets the embedded worker observe the same event axum does,
            // instead of racing a second signal handler against it.
            let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
            tokio::spawn(async move {
                shutdown_signal().await;
                // A closed receiver means the server is already unwinding.
                let _ = shutdown_tx.send(true);
            });

            let worker = self.options.worker_enabled.then(|| {
                let pool = state.pool();
                let telemetry = state.telemetry();
                let concurrency = self.options.worker_concurrency;
                let rx = shutdown_rx.clone();
                tracing::info!(
                    queues = ?jobs::QUEUES,
                    concurrency,
                    "starting embedded queue worker"
                );
                tokio::spawn(async move {
                    jobs::worker(pool, telemetry)
                        .concurrency(concurrency)
                        .run(shutdown_when_set(rx))
                        .await
                })
            });

            self.serve(app, listener, shutdown_when_set(shutdown_rx))
                .await;

            // `Worker::run` stops claiming and drains what's in flight before
            // returning, so joining here gives background jobs the same
            // graceful-shutdown guarantee in-flight requests already have.
            if let Some(worker) = worker {
                match worker.await {
                    Ok(Ok(())) => tracing::info!("embedded queue worker stopped"),
                    Ok(Err(err)) => tracing::error!(error = %err, "embedded queue worker failed"),
                    Err(err) => tracing::error!(error = %err, "embedded queue worker panicked"),
                }
            }

            Ok(())
        })
    }

    /// Serve `app` until `shutdown` resolves.
    ///
    /// The signal is passed in rather than awaited here so `run` can hand the
    /// same one to the embedded worker.
    async fn serve(
        &self,
        app: Router,
        listener: tokio::net::TcpListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) {
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown)
            .await
            .ok();
    }
}

/// Docs-header display name, sourced from `CHARTER_API_NAME` (falling back to
/// `"CHARTER API"`, matching `.env.example`).
fn display_name() -> String {
    std::env::var("CHARTER_API_NAME").unwrap_or_else(|_| "Charter API".to_owned())
}

/// Resolve once `rx` sees the shutdown flag set.
///
/// A send error is treated as shutdown too: the only way the sender goes away
/// is the signal task being dropped, which happens when the runtime is already
/// coming down.
async fn shutdown_when_set(mut rx: tokio::sync::watch::Receiver<bool>) {
    drop(rx.wait_for(|&stop| stop).await);
}

// signal handler registration failing is unrecoverable
#[allow(clippy::expect_used)]
async fn shutdown_signal() {
    let ctrl_c = async { tokio::signal::ctrl_c().await.expect("ctrl-c handler") };

    #[cfg(unix)]
    let term = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("sigterm handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();

    tokio::select! { () = ctrl_c => {}, () = term => {} }
}
