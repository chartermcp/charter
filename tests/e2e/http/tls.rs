use reqwest::{Certificate, Identity, StatusCode};

use crate::support::{TestCerts, World};

#[tokio::test]
async fn tls_serve_answers_get_up_over_https() {
    // Arrange
    let world = World::fresh().await;
    let certs = TestCerts::generate();
    let bundle = certs.server_bundle();
    world.spawn_serve(&[("SERVER_TLS_CERT", bundle.as_str())]).await;
    let client = https_client(&certs.ca_pem, None);
    let url = format!("https://127.0.0.1:{}/up", world.port());
    world.wait_until_up(&client, &url).await;

    // Act
    let response = client.get(&url).send().await.expect("GET /up over HTTPS");

    // Assert
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn tls_serve_rejects_plain_http_on_the_same_port() {
    // Arrange
    let world = World::fresh().await;
    let certs = TestCerts::generate();
    let bundle = certs.server_bundle();
    world.spawn_serve(&[("SERVER_TLS_CERT", bundle.as_str())]).await;
    let https = https_client(&certs.ca_pem, None);
    let https_url = format!("https://127.0.0.1:{}/up", world.port());
    world.wait_until_up(&https, &https_url).await;

    // Act
    let http = reqwest::Client::new();
    let result = http.get(format!("http://127.0.0.1:{}/up", world.port())).send().await;

    // Assert
    assert!(result.is_err(), "plain HTTP should not succeed on a TLS port");
}

#[tokio::test]
async fn mtls_rejects_a_client_without_a_certificate() {
    // Arrange
    let world = World::fresh().await;
    let certs = TestCerts::generate();
    let bundle = certs.server_bundle();
    world
        .spawn_serve(&[
            ("SERVER_TLS_CERT", bundle.as_str()),
            ("SERVER_TLS_CLIENT_CA", certs.ca_pem.as_str()),
        ])
        .await;
    let with_cert = https_client(&certs.ca_pem, Some(&certs.client_bundle()));
    let url = format!("https://127.0.0.1:{}/up", world.port());
    world.wait_until_up(&with_cert, &url).await;

    // Act
    let without_cert = https_client(&certs.ca_pem, None);
    let result = without_cert.get(&url).send().await;

    // Assert
    assert!(
        result.is_err(),
        "mTLS should reject a client that presents no certificate"
    );
}

#[tokio::test]
async fn mtls_accepts_a_client_certificate_signed_by_the_configured_ca() {
    // Arrange
    let world = World::fresh().await;
    let certs = TestCerts::generate();
    let bundle = certs.server_bundle();
    world
        .spawn_serve(&[
            ("SERVER_TLS_CERT", bundle.as_str()),
            ("SERVER_TLS_CLIENT_CA", certs.ca_pem.as_str()),
        ])
        .await;
    let client = https_client(&certs.ca_pem, Some(&certs.client_bundle()));
    let url = format!("https://127.0.0.1:{}/up", world.port());
    world.wait_until_up(&client, &url).await;

    // Act
    let response = client.get(&url).send().await.expect("GET /up over mTLS");

    // Assert
    assert_eq!(response.status(), StatusCode::OK);
}

fn https_client(ca_pem: &str, identity_pem: Option<&str>) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .add_root_certificate(Certificate::from_pem(ca_pem.as_bytes()).expect("ca pem"));

    if let Some(identity_pem) = identity_pem {
        builder = builder.identity(Identity::from_pem(identity_pem.as_bytes()).expect("client identity"));
    }

    builder.build().expect("https client")
}
