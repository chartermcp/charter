//! In-process TLS certificates for serve e2e tests. Private keys stay in memory or the test temp dir.

use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair, SanType};

/// CA, server, and client PEMs generated for one test.
#[derive(Debug, Clone)]
pub struct TestCerts {
    pub ca_pem: String,
    pub server_cert_pem: String,
    pub server_key_pem: String,
    pub client_cert_pem: String,
    pub client_key_pem: String,
}

impl TestCerts {
    /// Issue a localhost server certificate and a client certificate from a fresh CA.
    ///
    /// # Panics
    ///
    /// Panics when certificate generation fails.
    #[must_use]
    pub fn generate() -> Self {
        let ca_key = KeyPair::generate().expect("ca key");
        let mut ca_params = CertificateParams::new(vec!["Charter e2e CA".into()]).expect("ca params");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let issuer = CertifiedIssuer::self_signed(ca_params, ca_key).expect("ca cert");

        let server_key = KeyPair::generate().expect("server key");
        let mut server_params = CertificateParams::new(vec!["localhost".into()]).expect("server params");
        server_params.subject_alt_names = vec![
            SanType::DnsName("localhost".try_into().expect("localhost dns")),
            SanType::IpAddress(std::net::IpAddr::from([127, 0, 0, 1])),
        ];
        let server_cert = server_params.signed_by(&server_key, &issuer).expect("server cert");

        let client_key = KeyPair::generate().expect("client key");
        let client_params = CertificateParams::new(vec!["charter-e2e-client".into()]).expect("client params");
        let client_cert = client_params.signed_by(&client_key, &issuer).expect("client cert");

        Self {
            ca_pem: issuer.pem(),
            server_cert_pem: server_cert.pem(),
            server_key_pem: server_key.serialize_pem(),
            client_cert_pem: client_cert.pem(),
            client_key_pem: client_key.serialize_pem(),
        }
    }

    /// Server certificate and key in one PEM bundle.
    #[must_use]
    pub fn server_bundle(&self) -> String {
        format!("{}{}", self.server_cert_pem, self.server_key_pem)
    }

    /// Client certificate and key in one PEM bundle for reqwest identity.
    #[must_use]
    pub fn client_bundle(&self) -> String {
        format!("{}{}", self.client_cert_pem, self.client_key_pem)
    }
}
