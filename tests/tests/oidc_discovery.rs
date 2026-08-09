//! Tests the OIDC discovery path — fetching an issuer's signing keys over
//! HTTP against a `wiremock` stand-in, including key rotation and refresh
//! limits.
//!
//! Live Keycloak coverage is `#[ignore]`d at the bottom of the file.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::time::Duration;

use oidc::{DevIssuer, OidcConfig, OidcError, Validator};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const AUDIENCE: &str = "charter-control-plane";
const DISCOVERY_PATH: &str = "/.well-known/openid-configuration";
const JWKS_PATH: &str = "/protocol/openid-connect/certs";

async fn mount_discovery(server: &MockServer, issuer: &str) {
    let body = json!({
        "issuer": issuer,
        "jwks_uri": format!("{}{JWKS_PATH}", server.uri()),
        "authorization_endpoint": format!("{}/auth", server.uri()),
        "token_endpoint": format!("{}/token", server.uri()),
    });
    Mock::given(method("GET"))
        .and(path(DISCOVERY_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_jwks(server: &MockServer, issuer: &DevIssuer) {
    Mock::given(method("GET"))
        .and(path(JWKS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(issuer.jwks()))
        .mount(server)
        .await;
}

fn discovering(issuer_url: &str) -> Validator {
    Validator::discovering(
        OidcConfig::new(issuer_url, AUDIENCE),
        reqwest::Client::new(),
    )
}

fn mint(issuer: &DevIssuer) -> String {
    issuer
        .mint(
            "subject-1",
            "ops@example.test",
            "Ops",
            Duration::from_secs(300),
        )
        .expect("mint token")
}

#[tokio::test]
async fn discovery_fetches_keys_and_validates_a_token() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    mount_discovery(&server, &server.uri()).await;
    mount_jwks(&server, &idp).await;

    let claims = discovering(&server.uri())
        .verify(&mint(&idp))
        .await
        .expect("token verifies");

    assert_eq!(claims.sub, "subject-1");
    assert_eq!(claims.verified_email(), Some("ops@example.test"));
}

/// Issuer comparison is exact-match, so normalization must strip the
/// trailing slash before comparing.
#[tokio::test]
async fn a_trailing_slash_on_the_configured_issuer_is_tolerated() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    mount_discovery(&server, &server.uri()).await;
    mount_jwks(&server, &idp).await;

    let validator = discovering(&format!("{}/", server.uri()));

    assert!(validator.verify(&mint(&idp)).await.is_ok());
}

/// If the document claims a different issuer, its `jwks_uri` can't be
/// trusted — a redirect or a mistyped issuer URL could otherwise hand us
/// another party's keys, and every signature would then verify.
#[tokio::test]
async fn a_discovery_document_naming_another_issuer_is_refused() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    mount_discovery(&server, "https://attacker.example.test/realms/evil").await;
    mount_jwks(&server, &idp).await;

    let err = discovering(&server.uri())
        .verify(&mint(&idp))
        .await
        .expect_err("must refuse a mismatched discovery document");

    assert!(
        matches!(err, OidcError::IssuerMismatch { .. }),
        "expected IssuerMismatch, got {err:?}"
    );
}

/// Discovery succeeds, but the token's signature doesn't match any published
/// key.
#[tokio::test]
async fn a_token_signed_by_an_unpublished_key_is_refused() {
    let server = MockServer::start().await;
    let published = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    // Same issuer string and same `kid`, different keypair.
    let impostor = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("impostor");
    mount_discovery(&server, &server.uri()).await;
    mount_jwks(&server, &published).await;

    let err = discovering(&server.uri())
        .verify(&mint(&impostor))
        .await
        .expect_err("a foreign signature must not verify");

    assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
}

/// The cooldown is zeroed so the refetch isn't delayed by the abuse
/// protection tested in [`repeated_unknown_key_ids_do_not_hammer_the_idp`].
#[tokio::test]
async fn an_unknown_key_id_triggers_a_refetch() {
    let server = MockServer::start().await;
    let old = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("old");
    mount_discovery(&server, &server.uri()).await;

    // First response serves only the old key; capping it at one call proves
    // the next request is a genuine refetch, not a cache miss.
    Mock::given(method("GET"))
        .and(path(JWKS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(old.jwks()))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let mut config = OidcConfig::new(&server.uri(), AUDIENCE);
    config.forced_refresh_cooldown = Duration::ZERO;
    let validator = Validator::discovering(config, reqwest::Client::new());

    assert!(
        validator.verify(&mint(&old)).await.is_ok(),
        "precondition: the original key works"
    );

    // The issuer rotates: a new key, served from now on.
    let new = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-2").expect("new");
    Mock::given(method("GET"))
        .and(path(JWKS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(new.jwks()))
        .mount(&server)
        .await;

    assert!(
        validator.verify(&mint(&new)).await.is_ok(),
        "an unknown kid should force a refetch and pick up the rotated key"
    );

    // Refetching replaces the key set instead of merging it, so a key the
    // issuer withdrew stops verifying.
    assert!(
        validator.verify(&mint(&old)).await.is_err(),
        "a key the issuer withdrew must stop verifying"
    );
}

/// The cooldown limits how many bogus `kid`s can make Charter call the IdP,
/// so unauthenticated traffic can't be used to flood someone else's
/// infrastructure.
#[tokio::test]
async fn repeated_unknown_key_ids_do_not_hammer_the_idp() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    mount_discovery(&server, &server.uri()).await;
    mount_jwks(&server, &idp).await;

    let validator = discovering(&server.uri());
    assert!(
        validator.verify(&mint(&idp)).await.is_ok(),
        "warm the cache"
    );

    let before = server.received_requests().await.expect("requests").len();

    // Twenty tokens, each with a `kid` the issuer has never published.
    for i in 0..20 {
        let stranger = DevIssuer::generate_for(server.uri(), AUDIENCE, format!("bogus-{i}"))
            .expect("stranger");
        assert!(
            validator.verify(&mint(&stranger)).await.is_err(),
            "an unknown kid must not verify"
        );
    }

    let added = server.received_requests().await.expect("requests").len() - before;
    assert!(
        added <= 2,
        "20 unknown-kid tokens should collapse into at most one refetch \
         (discovery + jwks), saw {added} requests"
    );
}

/// Once keys have been fetched, an IdP outage must not take the control plane
/// down with it — the cached set keeps serving until the staleness ceiling.
#[tokio::test]
async fn a_cached_key_survives_an_idp_outage() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    mount_discovery(&server, &server.uri()).await;
    mount_jwks(&server, &idp).await;

    // A refresh interval of zero makes every lookup consider the cache stale,
    // so each call attempts a refetch — the situation an outage creates.
    let mut config = OidcConfig::new(&server.uri(), AUDIENCE);
    config.jwks_refresh_interval = Duration::ZERO;
    config.forced_refresh_cooldown = Duration::ZERO;
    let validator = Validator::discovering(config, reqwest::Client::new());

    assert!(
        validator.verify(&mint(&idp)).await.is_ok(),
        "warm the cache"
    );

    // The IdP falls over.
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(DISCOVERY_PATH))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    assert!(
        validator.verify(&mint(&idp)).await.is_ok(),
        "a previously fetched key should keep working while the IdP is down"
    );
}

/// With nothing cached, an unreachable IdP must be treated as a failure —
/// otherwise an outage would silently turn off control-plane authentication.
#[tokio::test]
async fn an_unreachable_idp_with_no_cache_fails_closed() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    Mock::given(method("GET"))
        .and(path(DISCOVERY_PATH))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let err = discovering(&server.uri())
        .verify(&mint(&idp))
        .await
        .expect_err("must fail closed");

    assert!(
        matches!(err, OidcError::KeysUnavailable(_)),
        "expected KeysUnavailable, got {err:?}"
    );
}

/// A discovery document that isn't JSON is a failure, not a reason to skip the
/// key check.
#[tokio::test]
async fn a_malformed_discovery_document_fails_closed() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), AUDIENCE, "key-1").expect("issuer");
    Mock::given(method("GET"))
        .and(path(DISCOVERY_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>not json</html>"))
        .mount(&server)
        .await;

    let err = discovering(&server.uri())
        .verify(&mint(&idp))
        .await
        .expect_err("must fail closed");

    assert!(matches!(err, OidcError::KeysUnavailable(_)), "{err:?}");
}

/// Audience is checked against keys fetched over the wire just as it is for a
/// static key set — a token minted for another client of the same realm is
/// still refused.
#[tokio::test]
async fn a_token_for_another_audience_is_refused_over_discovery() {
    let server = MockServer::start().await;
    let idp = DevIssuer::generate_for(server.uri(), "some-other-client", "key-1").expect("issuer");
    mount_discovery(&server, &server.uri()).await;
    mount_jwks(&server, &idp).await;

    let err = discovering(&server.uri())
        .verify(&mint(&idp))
        .await
        .expect_err("wrong audience must be refused");

    assert!(matches!(err, OidcError::Invalid(_)), "{err:?}");
}

/// Runs against a real Keycloak from `docker compose --profile keycloak up`.
///
/// The wiremock tests above cover Charter's side; this checks that an actual
/// identity provider's token satisfies it. Two non-default settings in
/// `deploy/keycloak/realm-charter-dev.json` matter: the `basic` client scope
/// (holds the `sub` mapper in Keycloak 26) and the audience mapper
/// (otherwise `aud` is `["account"]` instead of the client id).
///
/// `#[ignore]`d so CI doesn't depend on a container it doesn't start. Run
/// with: `cargo test -p integration-tests --test oidc_discovery -- --ignored`
#[tokio::test]
#[ignore = "requires `docker compose --profile keycloak up`"]
async fn a_live_keycloak_token_validates() {
    const REALM: &str = "http://localhost:8081/realms/charter-dev";
    const CLIENT: &str = "charter-control-plane";

    let http = reqwest::Client::new();
    let token = http
        .post(format!("{REALM}/protocol/openid-connect/token"))
        .form(&[
            ("client_id", CLIENT),
            ("username", "dev"),
            ("password", "dev"),
            ("grant_type", "password"),
        ])
        .send()
        .await
        .expect("keycloak reachable — is `docker compose --profile keycloak up` running?")
        .json::<serde_json::Value>()
        .await
        .expect("token response is json")["access_token"]
        .as_str()
        .expect("access_token in the response")
        .to_owned();

    let claims = Validator::discovering(OidcConfig::new(REALM, CLIENT), http)
        .verify(&token)
        .await
        .expect("a real Keycloak token must validate");

    assert_eq!(claims.iss, REALM);
    assert!(!claims.sub.is_empty(), "the realm must emit `sub`");
    assert_eq!(
        claims.verified_email(),
        Some("dev@charter.test"),
        "the realm must emit a verified email — that is what claims an admin row"
    );
}

/// A fabricated `kid` against the live realm. Reaching this error proves
/// discovery resolved and the key set parsed.
#[tokio::test]
#[ignore = "requires `docker compose --profile keycloak up`"]
async fn a_live_keycloak_realm_rejects_an_unknown_key_id() {
    const REALM: &str = "http://localhost:8081/realms/charter-dev";

    let validator = Validator::discovering(
        OidcConfig::new(REALM, "charter-control-plane"),
        reqwest::Client::new(),
    );
    let unknown_kid =
        DevIssuer::generate_for(REALM, "charter-control-plane", "not-a-real-kid").expect("issuer");

    let err = validator
        .verify(&mint(&unknown_kid))
        .await
        .expect_err("a fabricated key id cannot verify");

    assert!(
        matches!(err, OidcError::UnknownKeyId(_)),
        "expected the realm's keys to load and reject an unknown kid, got {err:?}"
    );
}
