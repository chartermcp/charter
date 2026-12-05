//! Blocking HTTPS clients with bundled Mozilla roots.
//!
//! reqwest 0.13's `rustls` feature verifies with the OS trust store by default.
//! Distroless and other minimal images ship no CA bundle, so builders here pin
//! Mozilla roots via `tls_certs_only`.

use reqwest::Certificate;

fn mozilla_root_certs() -> Vec<Certificate> {
    webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .filter_map(|der| Certificate::from_der(der.as_ref()).ok())
        .collect()
}

/// Apply bundled roots so the client does not need a system CA store.
pub(crate) fn with_mozilla_roots(builder: reqwest::blocking::ClientBuilder) -> reqwest::blocking::ClientBuilder {
    builder.tls_certs_only(mozilla_root_certs())
}
