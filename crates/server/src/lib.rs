mod error;
mod handlers;
mod jsonapi;
mod middleware;
mod router;
mod state;

pub use error::ApiError;
pub use router::router;
pub use state::AppState;

use std::net::SocketAddr;

use axum::Router;

pub struct Server {
    addr: SocketAddr,
    workers: Option<usize>,
    /// Binary's `CARGO_PKG_VERSION`, shown in the docs header. Threaded from the
    /// composition root so the docs report the application version rather than
    /// this crate's own (or the `openapi` crate's) version.
    version: &'static str,
    /// Whether to mount the `/docs` site. Set from the `--no-docs` flag; the
    /// `SNAAPI_DISABLE_DOCS` env opt-out is still honored on top of this.
    docs_enabled: bool,
}

impl Server {
    pub const fn new(
        addr: SocketAddr,
        workers: Option<usize>,
        version: &'static str,
        docs_enabled: bool,
    ) -> Self {
        Self {
            addr,
            workers,
            version,
            docs_enabled,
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
            let state = AppState::from_env().await.map_err(std::io::Error::other)?;
            let mut app = router(state.clone());
            // Mount the server-rendered docs site under `/docs`, unless disabled
            // via `--no-docs` or the `SNAAPI_DISABLE_DOCS` env opt-out. It shares
            // the same database pool so the docs always reflect the live registry
            // schema.
            if self.docs_enabled && !docs::disabled_from_env() {
                app = app.merge(docs::router(state.db(), display_name(), self.version));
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
