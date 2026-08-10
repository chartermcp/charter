//! Wire-level coverage for the `OpenAPI` spec endpoints (`/openapi.json` and
//! `/openapi.yaml`). Spec content itself is covered at the unit level in
//! `crates/openapi/src/spec.rs`; what's left here is what only a live server
//! can prove: JSON/YAML content negotiation, and that `openapi_enabled`
//! actually gates the routes.
//!
//! These two stay as separate `#[tokio::test]`s (not steps of one scenario)
//! because `openapi_endpoint_returns_404_when_disabled` needs a different
//! server topology (`openapi_enabled: false`) — a different container is
//! unavoidable.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{SpawnOptions, TestApp};
use serde_json::Value;

#[tokio::test]
async fn openapi_yaml_endpoint_returns_yaml_with_matching_paths() {
    let app = TestApp::spawn_with_homes_registry().await;

    let yaml_resp = reqwest::Client::new()
        .get(app.url("/openapi.yaml"))
        .send()
        .await
        .expect("openapi.yaml request");
    assert_eq!(yaml_resp.status(), 200);
    let ctype = yaml_resp.headers()["content-type"]
        .to_str()
        .expect("content-type")
        .to_owned();
    assert!(
        ctype.contains("yaml"),
        "expected a yaml content-type, got {ctype:?}"
    );
    let yaml_body = yaml_resp.text().await.expect("openapi.yaml body");
    let yaml_value: Value = serde_yaml_ng::from_str(&yaml_body).expect("parse yaml as Value");

    let json_body: Value = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .send()
        .await
        .expect("openapi.json request")
        .json()
        .await
        .expect("openapi.json body");

    let mut yaml_paths: Vec<String> = yaml_value["paths"]
        .as_object()
        .expect("yaml paths object")
        .keys()
        .cloned()
        .collect();
    let mut json_paths: Vec<String> = json_body["paths"]
        .as_object()
        .expect("json paths object")
        .keys()
        .cloned()
        .collect();
    yaml_paths.sort();
    json_paths.sort();
    assert_eq!(
        yaml_paths, json_paths,
        "yaml and json specs must list the same paths"
    );
}

#[tokio::test]
async fn openapi_endpoint_returns_404_when_disabled() {
    // No registry import: this test only asserts that the disabled flag
    // gates the openapi routes themselves, which doesn't depend on the
    // registry being populated.
    let app = TestApp::spawn_opts(SpawnOptions {
        openapi_enabled: false,
        ..SpawnOptions::default()
    })
    .await;

    let json_resp = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .send()
        .await
        .expect("openapi.json request");
    assert_eq!(json_resp.status(), 404);

    let yaml_resp = reqwest::Client::new()
        .get(app.url("/openapi.yaml"))
        .send()
        .await
        .expect("openapi.yaml request");
    assert_eq!(yaml_resp.status(), 404);
}
