//! TLS certificate sources for `charter serve`.

use std::sync::Arc;

use laravel::ErrorContext;
use laravel::config::Section;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig};

/// Certificate paths or PEM for terminating TLS on `serve`.
#[derive(Debug, Clone, Section)]
pub struct Tls {
    /// PEM file path, or PEM text, for the server certificate.
    #[env("SERVER_TLS_CERT")]
    pub cert: Option<String>,

    /// PEM file path, or PEM text, for the server private key. When unset, the key is read from the certificate.
    #[env("SERVER_TLS_KEY")]
    pub key: Option<String>,

    /// PEM file path, or PEM text, for the client CA bundle. When set, clients must present a certificate signed by this CA.
    #[env("SERVER_TLS_CLIENT_CA")]
    pub client_ca: Option<String>,
}

/// CLI flags and environment values before PEM loading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TlsSources {
    pub(crate) cert: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) client_ca: Option<String>,
}

/// Loaded TLS material ready to terminate HTTPS.
#[derive(Debug)]
pub(crate) struct LoadedTls {
    pub(crate) config: Arc<ServerConfig>,
    pub(crate) mtls: bool,
}

impl TlsSources {
    /// CLI flags win over the matching environment values.
    #[must_use]
    pub(crate) fn resolve(cert: Option<String>, key: Option<String>, client_ca: Option<String>, env: &Tls) -> Self {
        Self {
            cert: first_present(cert.as_deref(), env.cert.as_deref()),
            key: first_present(key.as_deref(), env.key.as_deref()),
            client_ca: first_present(client_ca.as_deref(), env.client_ca.as_deref()),
        }
    }
}

/// Load certificates and build a rustls server config, or `None` when TLS is unset.
///
/// # Errors
///
/// Returns an error when TLS settings are incomplete, a file cannot be read, or the PEM cannot be parsed.
pub(crate) async fn load(sources: &TlsSources) -> laravel::Result<Option<LoadedTls>> {
    match (&sources.cert, &sources.key, &sources.client_ca) {
        (None, None, None) => Ok(None),
        (None, Some(_), _) => Err(laravel::Error::msg(
            "a TLS key requires a certificate; set --tls-cert or SERVER_TLS_CERT",
        )),
        (None, None, Some(_)) => Err(laravel::Error::msg(
            "a client CA requires server TLS; set --tls-cert or SERVER_TLS_CERT",
        )),
        (Some(cert), key, client_ca) => {
            let cert_pem = read_pem_or_path(cert).await?;
            let key_pem = match key {
                Some(key) => Some(read_pem_or_path(key).await?),
                None => None,
            };
            let client_ca_pem = match client_ca {
                Some(client_ca) => Some(read_pem_or_path(client_ca).await?),
                None => None,
            };

            Ok(Some(server_config(
                &cert_pem,
                key_pem.as_deref().unwrap_or(&cert_pem),
                client_ca_pem.as_deref(),
            )?))
        }
    }
}

/// Read a PEM file, or return the value when it already contains PEM text.
///
/// # Errors
///
/// Returns an error when the path cannot be read.
pub(crate) async fn read_pem_or_path(value: &str) -> laravel::Result<String> {
    if is_pem(value) {
        return Ok(unescape_pem(value));
    }

    tokio::fs::read_to_string(value)
        .await
        .with_context(|| format!("could not read TLS material from `{value}`"))
}

fn server_config(cert_pem: &str, key_pem: &str, client_ca_pem: Option<&str>) -> laravel::Result<LoadedTls> {
    install_crypto_provider();

    let certs = certificates(cert_pem)?;
    let key = private_key(key_pem)?;
    let builder = ServerConfig::builder();
    let mut config = match client_ca_pem {
        Some(client_ca_pem) => {
            let verifier = client_verifier(client_ca_pem)?;
            builder.with_client_cert_verifier(verifier).with_single_cert(certs, key)
        }
        None => builder.with_no_client_auth().with_single_cert(certs, key),
    }
    .context("invalid TLS certificate or key")?;

    config.alpn_protocols = vec![b"http/1.1".to_vec()];

    Ok(LoadedTls {
        config: Arc::new(config),
        mtls: client_ca_pem.is_some(),
    })
}

fn certificates(pem: &str) -> laravel::Result<Vec<CertificateDer<'static>>> {
    let certs = CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .context("could not parse TLS certificate PEM")?;

    if certs.is_empty() {
        return Err(laravel::Error::msg("the TLS certificate PEM contains no certificates"));
    }

    Ok(certs)
}

fn private_key(pem: &str) -> laravel::Result<PrivateKeyDer<'static>> {
    PrivateKeyDer::from_pem_slice(pem.as_bytes()).context("the TLS certificate has no matching private key")
}

fn client_verifier(pem: &str) -> laravel::Result<Arc<dyn rustls::server::danger::ClientCertVerifier>> {
    let mut roots = RootCertStore::empty();
    for cert in certificates(pem)? {
        roots.add(cert).context("invalid client CA certificate")?;
    }

    if roots.is_empty() {
        return Err(laravel::Error::msg("client CA PEM contains no certificates"));
    }

    WebPkiClientVerifier::builder(Arc::new(roots))
        .build()
        .context("could not build the client certificate verifier")
}

fn install_crypto_provider() {
    // The framework installs aws-lc-rs when the application is built; this covers TLS setup if that has not run yet...
    // INTENTIONAL: a provider already installed by the framework or a previous call is success.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn first_present(flag: Option<&str>, env: Option<&str>) -> Option<String> {
    trimmed(flag).or_else(|| trimmed(env))
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

fn is_pem(value: &str) -> bool {
    value.contains("-----BEGIN")
}

fn unescape_pem(value: &str) -> String {
    value.replace("\\n", "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};

    fn install_provider() {
        install_crypto_provider();
    }

    struct PemPair {
        cert: String,
        key: String,
        bundle: String,
    }

    fn self_signed() -> PemPair {
        install_provider();
        let key = KeyPair::generate().expect("key pair");
        let cert = CertificateParams::new(vec!["localhost".into()])
            .expect("params")
            .self_signed(&key)
            .expect("self-signed cert");
        let cert_pem = cert.pem();
        let key_pem = key.serialize_pem();
        PemPair {
            bundle: format!("{cert_pem}{key_pem}"),
            cert: cert_pem,
            key: key_pem,
        }
    }

    fn ca_and_leaf() -> (PemPair, PemPair) {
        install_provider();
        let ca_key = KeyPair::generate().expect("ca key");
        let mut ca_params = CertificateParams::new(vec!["Charter Test CA".into()]).expect("ca params");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let issuer = CertifiedIssuer::self_signed(ca_params, ca_key).expect("ca cert");

        let leaf_key = KeyPair::generate().expect("leaf key");
        let leaf = CertificateParams::new(vec!["localhost".into()])
            .expect("leaf params")
            .signed_by(&leaf_key, &issuer)
            .expect("leaf cert");

        let ca = PemPair {
            bundle: format!("{}{}", issuer.pem(), issuer.key().serialize_pem()),
            cert: issuer.pem(),
            key: issuer.key().serialize_pem(),
        };
        let leaf = PemPair {
            bundle: format!("{}{}", leaf.pem(), leaf_key.serialize_pem()),
            cert: leaf.pem(),
            key: leaf_key.serialize_pem(),
        };
        (ca, leaf)
    }

    #[tokio::test]
    async fn pem_text_is_loaded_without_reading_a_path() {
        // Arrange
        let pair = self_signed();

        // Act
        let loaded = read_pem_or_path(&pair.cert).await.expect("pem text");

        // Assert
        assert_eq!(loaded, pair.cert);
    }

    #[tokio::test]
    async fn escaped_newlines_in_env_pem_are_restored() {
        // Arrange
        let pair = self_signed();
        let escaped = pair.cert.replace('\n', "\\n");

        // Act
        let loaded = read_pem_or_path(&escaped).await.expect("escaped pem");

        // Assert
        assert_eq!(loaded, pair.cert);
    }

    #[tokio::test]
    async fn a_path_is_read_when_the_value_is_not_pem() {
        // Arrange
        let pair = self_signed();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("cert.pem");
        tokio::fs::write(&path, &pair.cert).await.expect("write cert");

        // Act
        let loaded = read_pem_or_path(path.to_str().expect("utf-8 path"))
            .await
            .expect("path");

        // Assert
        assert_eq!(loaded, pair.cert);
    }

    #[tokio::test]
    async fn a_certificate_without_a_matching_key_is_an_error() {
        // Arrange
        let pair = self_signed();
        let other = self_signed();
        let sources = TlsSources {
            cert: Some(pair.cert),
            key: Some(other.key),
            client_ca: None,
        };

        // Act
        let error = load(&sources).await.expect_err("mismatched key");

        // Assert
        assert!(error.to_string().contains("invalid TLS certificate or key"), "{error}");
    }

    #[tokio::test]
    async fn a_missing_key_is_an_error_when_the_cert_has_none() {
        // Arrange
        let pair = self_signed();
        let sources = TlsSources {
            cert: Some(pair.cert),
            key: None,
            client_ca: None,
        };

        // Act
        let error = load(&sources).await.expect_err("missing key");

        // Assert
        assert!(error.to_string().contains("no matching private key"), "{error}");
    }

    #[tokio::test]
    async fn a_key_without_a_certificate_is_an_error() {
        // Arrange
        let pair = self_signed();
        let sources = TlsSources {
            cert: None,
            key: Some(pair.key),
            client_ca: None,
        };

        // Act
        let error = load(&sources).await.expect_err("key without cert");

        // Assert
        assert!(error.to_string().contains("TLS key requires a certificate"), "{error}");
    }

    #[tokio::test]
    async fn a_client_ca_without_server_tls_is_an_error() {
        // Arrange
        let (ca, _) = ca_and_leaf();
        let sources = TlsSources {
            cert: None,
            key: None,
            client_ca: Some(ca.cert),
        };

        // Act
        let error = load(&sources).await.expect_err("client ca without tls");

        // Assert
        assert!(error.to_string().contains("client CA requires server TLS"), "{error}");
    }

    #[tokio::test]
    async fn a_certificate_bundle_can_supply_the_omitted_key() {
        // Arrange
        let pair = self_signed();
        let sources = TlsSources {
            cert: Some(pair.bundle),
            key: None,
            client_ca: None,
        };

        // Act
        let loaded = load(&sources).await.expect("bundle").expect("tls");

        // Assert
        assert!(!loaded.mtls);
    }

    #[tokio::test]
    async fn unset_tls_sources_load_as_plain_http() {
        // Arrange
        let sources = TlsSources::default();

        // Act
        let loaded = load(&sources).await.expect("unset");

        // Assert
        assert!(loaded.is_none());
    }
}
