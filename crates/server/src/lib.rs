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
#[derive(Debug, Clone, Copy)]
pub struct ServerOptions {
    /// Mounts the `/docs` site. Cleared by `--no-docs`.
    pub docs_enabled: bool,
    /// Mounts `/openapi.json` and `/openapi.yaml`. Cleared by `--no-openapi`.
    pub openapi_enabled: bool,
    /// Mounts the `/v1/metadata` registry plane. Cleared by `--no-metadata`.
    pub metadata_enabled: bool,
    /// Mounts the `/mcp` mcp server. Cleared by `--no-mcp`.
    pub mcp_enabled: bool,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            docs_enabled: true,
            openapi_enabled: true,
            metadata_enabled: true,
            mcp_enabled: true,
        }
    }
}

pub struct Server {
    addr: SocketAddr,
    /// Postgres connection settings, from `--db` / `--max-connections` (which
    /// fall back to `DATABASE_URL` / `DATABASE_MAX_CONNECTIONS`). Passed in
    /// rather than read from the environment here so the flags are the single
    /// source of truth.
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
        // so an unset `--workers` still scales with the host.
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
            // Startup banner goes to stdout intentionally: the `serve` path
            // installs no tracing subscriber, so `tracing::info!` would be
            // swallowed. This is the one deliberate stdout write.
            #[allow(clippy::disallowed_macros, clippy::print_stdout)]
            {
                println!("listening on http://{}", listener.local_addr()?);
            }
            let state = AppState::connect(&self.db)
                .await
                .map_err(std::io::Error::other)?;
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
            if self.options.mcp_enabled && !handlers::mcp::disabled_from_env() {
                app = app.merge(handlers::mcp::router(&state));
            }

            self.serve(app, listener).await;
            Ok(())
        })
    }

    async fn serve(&self, app: Router, listener: tokio::net::TcpListener) {
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .ok();
    }
}

/// Docs-header display name, sourced from `CHARTER_API_NAME` (falling back to
/// `"CHARTER API"`, matching `.env.example`).
fn display_name() -> String {
    std::env::var("CHARTER_API_NAME").unwrap_or_else(|_| "Charter API".to_owned())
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
