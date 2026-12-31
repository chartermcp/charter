//! Serve Charter over HTTP, or over TLS when certificate settings are present.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use laravel::axum::extract::connect_info::Connected;
use laravel::axum::extract::{ConnectInfo, Request};
use laravel::axum::middleware::Next;
use laravel::axum::serve::{IncomingStream, Listener};
use laravel::console::{Console, command};
use laravel::prelude::*;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::config::tls::{self, Tls, TlsSources};

/// Serve the application.
#[command("serve", long_running, with_ticks)]
pub async fn serve(
    /// The address to listen on, instead of the server configuration's.
    #[arg(long, value_name = "ADDRESS")]
    host: Option<String>,
    /// The port to listen on, instead of the server configuration's.
    #[arg(long, value_name = "PORT")]
    port: Option<u16>,
    /// PEM file path, or PEM text, for the TLS certificate.
    #[arg(long, value_name = "CERT")]
    tls_cert: Option<String>,
    /// PEM file path, or PEM text, for the TLS private key. When omitted, the key is read from the certificate.
    #[arg(long, value_name = "KEY")]
    tls_key: Option<String>,
    /// PEM file path, or PEM text, for a client CA. When set, clients must present a certificate signed by that CA.
    #[arg(long, value_name = "CA")]
    tls_client_ca: Option<String>,
    app: &Application,
    console: &mut Console,
) -> laravel::Result<u8> {
    if cfg!(test) || app.config().app.env == laravel::config::app::Environment::Testing {
        console.error(
            "the `serve` command requires the application's binary; use HTTP requests to test the application in-process",
        );
        return Ok(1);
    }

    let host = host.unwrap_or_else(|| app.config().server.host.clone());
    let port = port.unwrap_or(app.config().server.port);
    let sources = TlsSources::resolve(tls_cert, tls_key, tls_client_ca, app.config().section::<Tls>());
    let tls = tls::load(&sources).await?;

    let server = async {
        match tls {
            None => app
                .clone()
                .serve((host.as_str(), port))
                .await
                .map_err(|error| laravel::Error::msg(format!("failed to serve on `{host}:{port}`: {error}"))),
            Some(tls) => serve_tls(app, console, &host, port, tls).await,
        }
    };
    super::worker::alongside(app.config(), server).await?;

    Ok(0)
}

async fn serve_tls(
    app: &Application,
    console: &mut Console,
    host: &str,
    port: u16,
    tls: tls::LoadedTls,
) -> laravel::Result<()> {
    let shutdown_timeout = *app.config().server.shutdown_timeout;
    let max_connections = app.config().server.max_connections;
    let shutdown = console.trap_shutdown()?;

    app.boot().await?;
    let router = app
        .clone()
        .into_router()
        .layer(laravel::axum::middleware::from_fn(mark_https));

    let listener = TcpListener::bind((host, port))
        .await
        .map_err(|error| laravel::Error::msg(format!("failed to serve on `{host}:{port}`: {error}")))?;
    let address = listener
        .local_addr()
        .map_err(|error| laravel::Error::msg(format!("failed to read the listen address: {error}")))?;

    if tls.mtls {
        console.info(format!(
            "Server running at `https://{address}` with client certificates required. Press Ctrl+C to stop."
        ));
    } else {
        console.info(format!("Server running at `https://{address}`. Press Ctrl+C to stop."));
    }

    let acceptor = TlsAcceptor::from(tls.config);
    let listener = TlsListener::new(listener, acceptor, max_connections);
    let make = router.into_make_service_with_connect_info::<TlsAddr>();
    let server = laravel::axum::serve(listener, make).with_graceful_shutdown({
        let shutdown = shutdown.clone();
        async move {
            shutdown.wait().await;
        }
    });

    tokio::select! {
        result = server => {
            result.map_err(|error| laravel::Error::msg(format!("failed to serve on `{host}:{port}`: {error}")))?;
        }
        () = async {
            shutdown.wait().await;
            console.info(format!("Stopping. Waiting up to {shutdown_timeout:?} for the work in progress."));
            tokio::time::sleep(shutdown_timeout).await;
        } => {
            console.warn(format!(
                "Stopped with work still in progress after {shutdown_timeout:?}."
            ));
        }
    }

    Ok(())
}

async fn mark_https(mut request: Request, next: Next) -> laravel::axum::response::Response {
    rewrite_https_uri(&mut request);
    if let Some(ConnectInfo(TlsAddr(address))) = request.extensions().get::<ConnectInfo<TlsAddr>>().copied() {
        request.extensions_mut().insert(ConnectInfo(address));
    }
    next.run(request).await
}

fn rewrite_https_uri(request: &mut Request) {
    if request.uri().scheme().is_some() {
        return;
    }

    let host = request
        .headers()
        .get(laravel::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .or_else(|| {
            request
                .uri()
                .authority()
                .map(laravel::axum::http::uri::Authority::as_str)
        })
        .unwrap_or("localhost");
    let path = request.uri().path_and_query().map_or("/", |path| path.as_str());

    if let Ok(uri) = format!("https://{host}{path}").parse() {
        *request.uri_mut() = uri;
    } else {
        tracing::debug!(%host, %path, "could not rewrite the request URI as HTTPS");
    }
}

struct TlsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    open: Option<Arc<Semaphore>>,
    ready: mpsc::Receiver<(TlsConnection, TlsAddr)>,
    ready_tx: mpsc::Sender<(TlsConnection, TlsAddr)>,
}

impl TlsListener {
    fn new(listener: TcpListener, acceptor: TlsAcceptor, max_connections: usize) -> Self {
        let handshake_slots = if max_connections == 0 {
            32
        } else {
            max_connections.clamp(1, 1024)
        };
        let (ready_tx, ready) = mpsc::channel(handshake_slots);
        Self {
            listener,
            acceptor,
            open: (max_connections > 0).then(|| Arc::new(Semaphore::new(max_connections.min(Semaphore::MAX_PERMITS)))),
            ready,
            ready_tx,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TlsAddr(SocketAddr);

impl Connected<IncomingStream<'_, TlsListener>> for TlsAddr {
    fn connect_info(stream: IncomingStream<'_, TlsListener>) -> Self {
        *stream.remote_addr()
    }
}

impl Listener for TlsListener {
    type Io = TlsConnection;
    type Addr = TlsAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                biased;
                ready = self.ready.recv() => {
                    if let Some(ready) = ready {
                        return ready;
                    }
                }
                accepted = accept_tcp(&self.listener, self.open.as_ref()) => {
                    if let Some((stream, address, permit)) = accepted {
                        spawn_handshake(&self.acceptor, &self.ready_tx, stream, address, permit);
                    }
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr().map(TlsAddr)
    }
}

async fn accept_tcp(
    listener: &TcpListener,
    open: Option<&Arc<Semaphore>>,
) -> Option<(TcpStream, SocketAddr, Option<OwnedSemaphorePermit>)> {
    // The semaphore is never closed, so acquiring only waits...
    // INTENTIONAL: AcquireError only happens if the semaphore is closed.
    let permit = match open {
        Some(open) => Arc::clone(open).acquire_owned().await.ok(),
        None => None,
    };

    match listener.accept().await {
        Ok((stream, address)) => {
            // Send each response chunk as soon as it's written, rather than wait to fill a packet...
            // INTENTIONAL: nodelay is best-effort; a failed setsockopt still leaves a usable socket.
            let _ = stream.set_nodelay(true);
            Some((stream, address, permit))
        }
        Err(error) => {
            tracing::debug!(%error, "failed to accept a TCP connection");
            tokio::time::sleep(Duration::from_millis(50)).await;
            None
        }
    }
}

fn spawn_handshake(
    acceptor: &TlsAcceptor,
    ready_tx: &mpsc::Sender<(TlsConnection, TlsAddr)>,
    stream: TcpStream,
    address: SocketAddr,
    permit: Option<OwnedSemaphorePermit>,
) {
    let acceptor = acceptor.clone();
    let ready_tx = ready_tx.clone();
    tokio::spawn(async move {
        match acceptor.accept(stream).await {
            Ok(stream) => {
                let connection = (
                    TlsConnection {
                        stream,
                        _permit: permit,
                    },
                    TlsAddr(address),
                );
                // INTENTIONAL: a closed receiver means the server is shutting down.
                let _ = ready_tx.send(connection).await;
            }
            Err(error) => {
                tracing::debug!(%error, "TLS handshake failed");
            }
        }
    });
}

struct TlsConnection {
    stream: TlsStream<TcpStream>,
    _permit: Option<OwnedSemaphorePermit>,
}

impl AsyncRead for TlsConnection {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for TlsConnection {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
