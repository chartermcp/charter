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
}

impl Server {
    pub const fn new(addr: SocketAddr, workers: Option<usize>) -> Self {
        Self { addr, workers }
    }

    /// Build the runtime and block the calling thread until the server shuts down.
    pub fn run(&self) -> std::io::Result<()> {
        // Default to the available parallelism, falling back to a single worker,
        // so an unset `--workers` still scales with the host.
        let workers = self
            .workers
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, std::num::NonZero::get));

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;

        rt.block_on(async {
            // Bind (and report the port) before connecting to the database, so the
            // address is visible immediately and port conflicts fail fast. Using
            // `local_addr` keeps an ephemeral port (`:0`) discoverable.
            let listener = tokio::net::TcpListener::bind(self.addr).await?;
            println!("listening on http://{}", listener.local_addr()?);
            let state = AppState::from_env()
                .await
                .map_err(std::io::Error::other)?;
            let app = router(state);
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
