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
mod handlers;
mod http;
pub mod jobs;
mod middleware;
mod router;
mod services;
mod state;
mod telemetry;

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
pub use state::{AppState, Backends};

use std::future::Future;
use std::net::SocketAddr;

use axum::Router;
use axum::middleware::from_fn_with_state;

/// The `/v1/metadata` registry CRUD (`resources`/`fields`/`permissions`/
/// `webhooks`), pre-gated with `require_admin`.
///
/// [`metadata_router`] itself ships ungated so callers can layer their own
/// guards; kept separate from `router` so `--no-metadata` /
/// `CHARTER_DISABLE_METADATA` can drop just this subtree.
pub fn registry_router(state: AppState) -> Router {
    handlers::metadata::router(state.clone()).layer(from_fn_with_state(
        state,
        middleware::require_admin::require_admin,
    ))
}

/// Toggles for the optional sub-routers, set from the `serve` flags. Each
/// field is mounted only when both the flag and its env opt-out allow it.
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
    /// Runs [`db::ensure_schema`] once after connecting. Cleared by
    /// `--no-schema-init` / `CHARTER_DISABLE_SCHEMA_INIT` for deployments
    /// that migrate out-of-band and want a missing table to fail loudly.
    pub schema_init_enabled: bool,
    /// Runs an embedded [`queue::Worker`] over [`jobs::QUEUES`] alongside the
    /// HTTP server. Set by `--worker` on `serve`; always on under `charter dev`.
    pub worker_enabled: bool,
    /// In-flight job cap for the embedded worker. Ignored when
    /// `worker_enabled` is false.
    pub worker_concurrency: usize,
    /// Telemetry port, threaded onto `AppState` and the embedded worker.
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
    /// Postgres connection settings, resolved by the composition root and
    /// passed in so this crate stays free of environment lookups.
    db: db::ConnectOptions,
    workers: Option<usize>,
    /// Binary's `CARGO_PKG_VERSION`, shown in the docs header.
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
        // Default to available parallelism so an unset `CHARTER_HTTP_WORKERS`
        // still scales with the host.
        let workers = self.workers.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
        });

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;

        rt.block_on(async {
            // Bind before connecting to the DB so port conflicts fail fast.
            let listener = tokio::net::TcpListener::bind(self.addr).await?;
            tracing::info!("listening on http://{}", listener.local_addr()?);
            let state = AppState::connect(&self.db)
                .await
                .map_err(std::io::Error::other)?
                .with_telemetry(std::sync::Arc::clone(&self.options.telemetry));

            // Before any router is mounted: the docs renderer queries the
            // registry on first request, so the schema must already exist.
            // DDL is `CREATE TABLE IF NOT EXISTS`, so this is a no-op on an
            // already-migrated database.
            if self.options.schema_init_enabled {
                db::ensure_schema(&state.pool(), &[ledger::STATEMENTS])
                    .await
                    .map_err(std::io::Error::other)?;
            } else {
                tracing::info!("schema init disabled; assuming an already-migrated database");
            }

            let mut app = router(state.clone());
            if self.options.docs_enabled && !docs::disabled_from_env() {
                app = app.merge(docs::router(state.db(), display_name(), self.version));
            }
            // Outside the auth/resource middleware so probes and client
            // generators can read the schema without credentials.
            if self.options.openapi_enabled && !handlers::openapi::disabled_from_env() {
                app = app.merge(handlers::openapi::router(state.clone()));
            }

            // Pre-gated (`require_admin`), like the `ledger` plane in `router()`.
            if self.options.metadata_enabled && !handlers::metadata::disabled_from_env() {
                app = app.merge(registry_router(state.clone()));
            }

            if self.options.mcp_enabled && !mcp_server::disabled_from_env() {
                app = app.merge(mcp_server::DatabaseService::new(state.db()).to_http());
            }

            // Outermost, after every merge, so it sees every route and opens
            // exactly one span per request.
            let app = otel::instrument(app, state.telemetry());

            // Lets the embedded worker observe the same shutdown event axum
            // does, instead of racing a second handler.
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

            // `Worker::run` drains in-flight jobs before returning, so joining
            // here gives them the same graceful-shutdown guarantee requests have.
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
