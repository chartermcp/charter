use std::net::SocketAddr;

use axum::Router;

pub struct AppState {
    addr: SocketAddr,
    workers: Option<usize>,
}

impl AppState {
    pub const fn new(addr: SocketAddr, workers: Option<usize>) -> Self {
        Self { addr, workers }
    }
}

pub struct Server {
    app: AppState,
}

impl Server {
    pub fn new(addr: SocketAddr, workers: Option<usize>) -> Self {
        Self {
            app: AppState::new(addr, workers),
        }
    }

    /// Build the runtime and block the calling thread until the server shuts down.
    pub fn run(&self) -> std::io::Result<()> {
        // Default to the available parallelism, falling back to a single worker,
        // so an unset `--workers` still scales with the host.
        let workers = self.app.workers.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
        });

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;

        rt.block_on(async {
            let app = self.router();
            let listener = tokio::net::TcpListener::bind(self.app.addr).await?;
            self.serve(app, listener).await;
            Ok(())
        })
    }

    pub fn router(&self) -> Router {
        Router::new().route("/", axum::routing::get(|| async { "dddddd" }))
    }

    async fn serve(&self, app: Router, listener: tokio::net::TcpListener) {
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .ok();
    }
}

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

    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}
