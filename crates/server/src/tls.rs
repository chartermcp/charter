//! Optional TLS / mTLS for the API listener: PEM → rustls config, client-cert
//! extraction, and an axum [`Listener`] that handshakes before accept returns.

use std::borrow::Cow;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Once};
use std::time::Duration;

use axum::extract::Request;
use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::middleware::Next;
use axum::response::Response;
use axum::serve::Listener;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use x509_parser::extensions::GeneralName;

/// Ready-to-serve rustls configuration built from PEM material.
#[derive(Clone, Debug)]
pub struct TlsConfig {
    config: Arc<ServerConfig>,
}

/// Failure building a [`TlsConfig`] from PEM (cert/key mismatch, bad CA, …).
#[derive(Debug, thiserror::Error)]
pub enum TlsConfigError {
    /// Server certificate chain PEM was empty or could not be parsed.
    #[error("invalid server certificate PEM: {0}")]
    InvalidCert(String),

    /// Server private key PEM was empty or could not be parsed.
    #[error("invalid server private key PEM: {0}")]
    InvalidKey(String),

    /// Certificate and private key were parseable but do not form a usable pair.
    #[error("server certificate and private key do not match: {0}")]
    CertKeyMismatch(String),

    /// Client CA bundle PEM was empty or could not be parsed.
    #[error("invalid client CA PEM: {0}")]
    InvalidClientCa(String),

    /// rustls rejected the client-certificate verifier built from the CA bundle.
    #[error("failed to build client certificate verifier: {0}")]
    ClientVerifier(String),
}

/// Peer leaf certificate presented during an mTLS handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCertificate {
    /// Subject DN formatted as RFC 4514.
    pub subject: String,
    /// DNS, IP, URI, and email SANs from the leaf certificate.
    pub sans: Vec<String>,
}

impl TlsConfig {
    /// Build a server config from PEM bytes (real newlines or the two-character `\n` sequence).
    ///
    /// Path-or-inline resolution belongs to the CLI; this only parses PEM.
    ///
    /// # Errors
    ///
    /// Returns [`TlsConfigError`] when any PEM is empty/unparseable, the cert
    /// and key do not match, or the client CA verifier cannot be built.
    pub fn from_pem(
        cert_pem: &[u8],
        key_pem: &[u8],
        client_ca_pem: Option<&[u8]>,
    ) -> Result<Self, TlsConfigError> {
        ensure_crypto_provider();

        let cert_pem = normalize_pem(cert_pem);
        let key_pem = normalize_pem(key_pem);

        let certs = parse_certs(cert_pem.as_ref()).map_err(TlsConfigError::InvalidCert)?;
        if certs.is_empty() {
            return Err(TlsConfigError::InvalidCert(
                "no certificates found".to_owned(),
            ));
        }

        let key = parse_private_key(key_pem.as_ref()).map_err(TlsConfigError::InvalidKey)?;

        let builder = match client_ca_pem {
            Some(ca_pem) => {
                let ca_pem = normalize_pem(ca_pem);
                let ca_certs =
                    parse_certs(ca_pem.as_ref()).map_err(TlsConfigError::InvalidClientCa)?;
                if ca_certs.is_empty() {
                    return Err(TlsConfigError::InvalidClientCa(
                        "no certificates found".to_owned(),
                    ));
                }
                let mut roots = RootCertStore::empty();
                for cert in ca_certs {
                    roots
                        .add(cert)
                        .map_err(|err| TlsConfigError::InvalidClientCa(err.to_string()))?;
                }
                let verifier = WebPkiClientVerifier::builder(Arc::new(roots))
                    .build()
                    .map_err(|err| TlsConfigError::ClientVerifier(err.to_string()))?;
                ServerConfig::builder().with_client_cert_verifier(verifier)
            }
            None => ServerConfig::builder().with_no_client_auth(),
        };

        let mut config = builder
            .with_single_cert(certs, key)
            .map_err(|err| TlsConfigError::CertKeyMismatch(err.to_string()))?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

        Ok(Self {
            config: Arc::new(config),
        })
    }

    fn acceptor(&self) -> TlsAcceptor {
        TlsAcceptor::from(Arc::clone(&self.config))
    }
}

impl ClientCertificate {
    /// Parse subject and SANs from a DER-encoded leaf certificate.
    ///
    /// # Errors
    ///
    /// Returns an error string when the DER is not a parseable X.509 certificate.
    pub fn from_der(der: &[u8]) -> Result<Self, String> {
        let (_, cert) = x509_parser::parse_x509_certificate(der)
            .map_err(|err| format!("x509 parse failed: {err}"))?;
        let subject = cert.subject().to_string();
        let mut sans = Vec::new();
        if let Ok(Some(ext)) = cert.subject_alternative_name() {
            for name in &ext.value.general_names {
                match name {
                    GeneralName::DNSName(dns) => sans.push((*dns).to_owned()),
                    GeneralName::RFC822Name(email) => sans.push((*email).to_owned()),
                    GeneralName::URI(uri) => sans.push((*uri).to_owned()),
                    GeneralName::IPAddress(bytes) => {
                        if let Some(ip) = format_ip_san(bytes) {
                            sans.push(ip);
                        }
                    }
                    GeneralName::OtherName(_, _)
                    | GeneralName::X400Address(_)
                    | GeneralName::DirectoryName(_)
                    | GeneralName::EDIPartyName(_)
                    | GeneralName::RegisteredID(_)
                    | GeneralName::Invalid(_, _) => {}
                }
            }
        }
        Ok(Self { subject, sans })
    }
}

/// Remap TLS peer info into [`ConnectInfo<SocketAddr>`] plus optional [`ClientCertificate`],
/// and emit one info event when a client cert was present.
pub(crate) async fn tls_peer_middleware(mut req: Request, next: Next) -> Response {
    if let Some(ConnectInfo(info)) = req.extensions_mut().remove::<ConnectInfo<TlsPeerInfo>>() {
        req.extensions_mut().insert(ConnectInfo(info.peer));
        if let Some(cert) = info.client_cert {
            tracing::info!(
                tls.client.subject = %cert.subject,
                tls.client.san = ?cert.sans,
                "client certificate presented"
            );
            req.extensions_mut().insert(cert);
        }
    }
    next.run(req).await
}

/// TCP + rustls acceptor that only returns after a successful handshake.
pub(crate) struct TlsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

impl TlsListener {
    pub(crate) fn new(listener: TcpListener, tls: &TlsConfig) -> Self {
        Self {
            listener,
            acceptor: tls.acceptor(),
        }
    }
}

/// Stream handed to hyper after a successful TLS handshake.
pub(crate) struct TlsConn {
    stream: TlsStream<TcpStream>,
    client_cert: Option<ClientCertificate>,
}

impl AsyncRead for TlsConn {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for TlsConn {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}

impl Listener for TlsListener {
    type Io = TlsConn;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (stream, peer) = match self.listener.accept().await {
                Ok(tup) => tup,
                Err(err) => {
                    handle_accept_error(err).await;
                    continue;
                }
            };

            match self.acceptor.accept(stream).await {
                Ok(tls_stream) => {
                    let client_cert = tls_stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|certs| certs.first())
                        .and_then(|der| ClientCertificate::from_der(der.as_ref()).ok());
                    return (
                        TlsConn {
                            stream: tls_stream,
                            client_cert,
                        },
                        peer,
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        peer = %peer,
                        reason = %err,
                        "TLS handshake failed"
                    );
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

/// Peer address plus optional client cert, inserted via
/// [`Router::into_make_service_with_connect_info`] before [`tls_peer_middleware`] splits it.
#[derive(Clone, Debug)]
pub(crate) struct TlsPeerInfo {
    peer: SocketAddr,
    client_cert: Option<ClientCertificate>,
}

impl Connected<axum::serve::IncomingStream<'_, TlsListener>> for TlsPeerInfo {
    fn connect_info(stream: axum::serve::IncomingStream<'_, TlsListener>) -> Self {
        Self {
            peer: *stream.remote_addr(),
            client_cert: stream.io().client_cert.clone(),
        }
    }
}

fn ensure_crypto_provider() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // Already-installed is fine when tests or another crate installed ring first.
        drop(rustls::crypto::ring::default_provider().install_default());
    });
}

fn normalize_pem(bytes: &[u8]) -> Cow<'_, [u8]> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Cow::Borrowed(bytes);
    };
    if text.contains("\\n") {
        Cow::Owned(text.replace("\\n", "\n").into_bytes())
    } else {
        Cow::Borrowed(bytes)
    }
}

fn parse_certs(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, String> {
    let mut reader = io::Cursor::new(pem);
    rustls_pemfile::certs(&mut reader)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| err.to_string())
}

fn parse_private_key(pem: &[u8]) -> Result<PrivateKeyDer<'static>, String> {
    let mut reader = io::Cursor::new(pem);
    rustls_pemfile::private_key(&mut reader)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| "no private key found".to_owned())
}

fn format_ip_san(bytes: &[u8]) -> Option<String> {
    match *bytes {
        [a, b, c, d] => Some(IpAddr::V4(Ipv4Addr::new(a, b, c, d)).to_string()),
        _ if bytes.len() == 16 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(bytes);
            Some(IpAddr::V6(Ipv6Addr::from(octets)).to_string())
        }
        _ => None,
    }
}

async fn handle_accept_error(err: io::Error) {
    if matches!(
        err.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    ) {
        return;
    }
    tracing::error!(error = %err, "accept error");
    tokio::time::sleep(Duration::from_secs(1)).await;
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Duration;

    use axum::Router;
    use axum::extract::{ConnectInfo, Extension};
    use axum::middleware::from_fn;
    use axum::routing::get;
    use rcgen::{
        BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
        IsCa, Issuer, KeyPair, KeyUsagePurpose,
    };
    use rustls::ClientConfig;
    use rustls::pki_types::ServerName;
    use rustls::pki_types::pem::PemObject;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_rustls::TlsConnector;

    use super::{
        ClientCertificate, TlsConfig, TlsConfigError, TlsListener, TlsPeerInfo, tls_peer_middleware,
    };
    use crate::handlers::health::healthz_only_router;

    #[expect(clippy::struct_field_names)]
    struct Fixture {
        ca_cert_pem: String,
        server_cert_pem: String,
        server_key_pem: String,
        client_cert_pem: String,
        client_key_pem: String,
        other_client_cert_pem: String,
        other_client_key_pem: String,
    }

    fn mint_fixture() -> Fixture {
        let ca_key = KeyPair::generate().unwrap();
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let mut ca_dn = DistinguishedName::new();
        ca_dn.push(DnType::CommonName, "test-ca");
        ca_params.distinguished_name = ca_dn;
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let ca_issuer = Issuer::new(ca_params, &ca_key);

        let server_key = KeyPair::generate().unwrap();
        let mut server_params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        let mut server_dn = DistinguishedName::new();
        server_dn.push(DnType::CommonName, "localhost");
        server_params.distinguished_name = server_dn;
        server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let server_cert = server_params.signed_by(&server_key, &ca_issuer).unwrap();

        let client_key = KeyPair::generate().unwrap();
        let mut client_params = CertificateParams::new(vec!["client.example".to_owned()]).unwrap();
        let mut client_dn = DistinguishedName::new();
        client_dn.push(DnType::CommonName, "mtls-client");
        client_params.distinguished_name = client_dn;
        client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let client_cert = client_params.signed_by(&client_key, &ca_issuer).unwrap();

        // Separate CA so a cert from it is untrusted by the server verifier.
        let other_ca_key = KeyPair::generate().unwrap();
        let mut other_ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        other_ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        other_ca_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let mut other_ca_dn = DistinguishedName::new();
        other_ca_dn.push(DnType::CommonName, "other-ca");
        other_ca_params.distinguished_name = other_ca_dn;
        let other_issuer = Issuer::new(other_ca_params, &other_ca_key);

        let other_client_key = KeyPair::generate().unwrap();
        let mut other_client_params =
            CertificateParams::new(vec!["other-client.example".to_owned()]).unwrap();
        let mut other_dn = DistinguishedName::new();
        other_dn.push(DnType::CommonName, "other-client");
        other_client_params.distinguished_name = other_dn;
        other_client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let other_client_cert = other_client_params
            .signed_by(&other_client_key, &other_issuer)
            .unwrap();

        Fixture {
            ca_cert_pem: ca_cert.pem(),
            server_cert_pem: server_cert.pem(),
            server_key_pem: server_key.serialize_pem(),
            client_cert_pem: client_cert.pem(),
            client_key_pem: client_key.serialize_pem(),
            other_client_cert_pem: other_client_cert.pem(),
            other_client_key_pem: other_client_key.serialize_pem(),
        }
    }

    #[test]
    fn from_pem_accepts_matching_cert_and_key() {
        let f = mint_fixture();
        TlsConfig::from_pem(
            f.server_cert_pem.as_bytes(),
            f.server_key_pem.as_bytes(),
            None,
        )
        .unwrap();
    }

    #[test]
    fn from_pem_normalizes_escaped_newlines() {
        let f = mint_fixture();
        let cert = f.server_cert_pem.replace('\n', "\\n");
        let key = f.server_key_pem.replace('\n', "\\n");
        TlsConfig::from_pem(cert.as_bytes(), key.as_bytes(), None).unwrap();
    }

    #[test]
    fn from_pem_rejects_cert_key_mismatch() {
        let f = mint_fixture();
        let other_key = KeyPair::generate().unwrap().serialize_pem();
        let err = TlsConfig::from_pem(f.server_cert_pem.as_bytes(), other_key.as_bytes(), None)
            .unwrap_err();
        assert!(
            matches!(err, TlsConfigError::CertKeyMismatch(_)),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn from_pem_rejects_unparseable_client_ca() {
        let f = mint_fixture();
        let err = TlsConfig::from_pem(
            f.server_cert_pem.as_bytes(),
            f.server_key_pem.as_bytes(),
            Some(b"not-a-pem"),
        )
        .unwrap_err();
        assert!(
            matches!(err, TlsConfigError::InvalidClientCa(_)),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn client_certificate_extracts_subject_and_dns_san() {
        let f = mint_fixture();
        let der = rustls::pki_types::CertificateDer::from_pem_slice(f.client_cert_pem.as_bytes())
            .unwrap();
        let parsed = ClientCertificate::from_der(der.as_ref()).unwrap();
        assert!(
            parsed.subject.contains("CN=mtls-client"),
            "subject={}",
            parsed.subject
        );
        assert!(
            parsed.sans.iter().any(|s| s == "client.example"),
            "sans={:?}",
            parsed.sans
        );
    }

    // Path vs inline PEM loading lives in the CLI; TlsConfig::from_pem only sees bytes.

    async fn spawn_tls_app(
        tls: TlsConfig,
        app: Router,
    ) -> (SocketAddr, tokio::sync::oneshot::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tls_listener = TlsListener::new(listener, &tls);
        let app = app.layer(from_fn(tls_peer_middleware));
        tokio::spawn(async move {
            axum::serve(
                tls_listener,
                app.into_make_service_with_connect_info::<TlsPeerInfo>(),
            )
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await
            .ok();
        });
        // Let the accept loop start.
        tokio::task::yield_now().await;
        (addr, tx)
    }

    fn client_config(roots_pem: &str, client: Option<(&str, &str)>) -> ClientConfig {
        super::ensure_crypto_provider();
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls_pemfile::certs(&mut roots_pem.as_bytes()) {
            roots.add(cert.unwrap()).unwrap();
        }
        let builder = ClientConfig::builder().with_root_certificates(roots);
        match client {
            Some((cert_pem, key_pem)) => {
                let certs: Vec<_> = rustls_pemfile::certs(&mut cert_pem.as_bytes())
                    .collect::<Result<_, _>>()
                    .unwrap();
                let key = rustls_pemfile::private_key(&mut key_pem.as_bytes())
                    .unwrap()
                    .unwrap();
                builder.with_client_auth_cert(certs, key).unwrap()
            }
            None => builder.with_no_client_auth(),
        }
    }

    async fn tls_http_get(
        addr: SocketAddr,
        client_cfg: ClientConfig,
        path: &str,
    ) -> Result<(u16, String), String> {
        let connector = TlsConnector::from(Arc::new(client_cfg));
        let tcp = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
        let server_name = ServerName::try_from("localhost").unwrap();
        let mut stream = connector
            .connect(server_name, tcp)
            .await
            .map_err(|e| e.to_string())?;
        let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        stream
            .read_to_end(&mut buf)
            .await
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&buf);
        let status = text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .ok_or_else(|| format!("no status in response: {text}"))?;
        Ok((status, text.into_owned()))
    }

    #[tokio::test]
    async fn plaintext_on_tls_port_gets_no_http_response() {
        let f = mint_fixture();
        let tls = TlsConfig::from_pem(
            f.server_cert_pem.as_bytes(),
            f.server_key_pem.as_bytes(),
            None,
        )
        .unwrap();
        let app = Router::new().route("/", get(|| async { "ok" }));
        let (addr, shutdown) = spawn_tls_app(tls, app).await;

        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        let read = tokio::time::timeout(Duration::from_millis(300), stream.read(&mut buf)).await;
        match read {
            Ok(Ok(0) | Err(_)) | Err(_) => {}
            Ok(Ok(n)) => {
                let body = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    !body.starts_with("HTTP/"),
                    "unexpected HTTP response: {body}"
                );
            }
        }

        let _ = shutdown.send(());
    }

    #[tokio::test]
    async fn missing_client_cert_is_rejected_when_ca_configured() {
        let f = mint_fixture();
        let tls = TlsConfig::from_pem(
            f.server_cert_pem.as_bytes(),
            f.server_key_pem.as_bytes(),
            Some(f.ca_cert_pem.as_bytes()),
        )
        .unwrap();
        let app = Router::new().route("/", get(|| async { "ok" }));
        let (addr, shutdown) = spawn_tls_app(tls, app).await;

        let cfg = client_config(&f.ca_cert_pem, None);
        let err = tls_http_get(addr, cfg, "/").await.unwrap_err();
        assert!(!err.is_empty(), "expected handshake failure");

        let _ = shutdown.send(());
    }

    #[tokio::test]
    async fn wrong_client_cert_is_rejected() {
        let f = mint_fixture();
        let tls = TlsConfig::from_pem(
            f.server_cert_pem.as_bytes(),
            f.server_key_pem.as_bytes(),
            Some(f.ca_cert_pem.as_bytes()),
        )
        .unwrap();
        let app = Router::new().route("/", get(|| async { "ok" }));
        let (addr, shutdown) = spawn_tls_app(tls, app).await;

        let cfg = client_config(
            &f.ca_cert_pem,
            Some((&f.other_client_cert_pem, &f.other_client_key_pem)),
        );
        let err = tls_http_get(addr, cfg, "/").await.unwrap_err();
        assert!(!err.is_empty(), "expected handshake failure");

        let _ = shutdown.send(());
    }

    #[tokio::test]
    async fn trusted_client_cert_reaches_handler() {
        async fn handler(
            ConnectInfo(peer): ConnectInfo<SocketAddr>,
            Extension(cert): Extension<ClientCertificate>,
        ) -> String {
            assert!(peer.ip().is_loopback());
            format!("{}|{}", cert.subject, cert.sans.join(","))
        }

        let f = mint_fixture();
        let tls = TlsConfig::from_pem(
            f.server_cert_pem.as_bytes(),
            f.server_key_pem.as_bytes(),
            Some(f.ca_cert_pem.as_bytes()),
        )
        .unwrap();

        let app = Router::new().route("/", get(handler));
        let (addr, shutdown) = spawn_tls_app(tls, app).await;

        let cfg = client_config(
            &f.ca_cert_pem,
            Some((&f.client_cert_pem, &f.client_key_pem)),
        );
        let (status, body) = tls_http_get(addr, cfg, "/").await.unwrap();
        assert_eq!(status, 200);
        assert!(
            body.contains("CN=mtls-client") && body.contains("client.example"),
            "body={body}"
        );

        let _ = shutdown.send(());
    }

    #[tokio::test]
    async fn healthz_only_router_serves_ok_and_404() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            axum::serve(listener, healthz_only_router())
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
                .ok();
        });
        tokio::task::yield_now().await;

        let client = reqwest::Client::new();
        let ok = client
            .get(format!("http://{addr}/healthz"))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        assert_eq!(ok.text().await.unwrap(), "ok");

        let missing = client
            .get(format!("http://{addr}/readyz"))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 404);

        let _ = tx.send(());
    }
}
