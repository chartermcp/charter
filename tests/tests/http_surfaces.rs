//! Wire-level coverage for the `/docs` site and the `OpenAPI` spec endpoints
//! (`/openapi.json`, `/openapi.yaml`): that `docs_enabled`/`openapi_enabled`
//! actually gate their routes, and that the enabled routes render correctly
//! (docs as HTML, openapi with JSON/YAML content negotiation and matching
//! paths). Spec and page content themselves are out of scope — covered at
//! the unit level in `crates/openapi/src/spec.rs` and not at all yet for
//! `crates/docs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{SpawnOptions, TestApp, step};
use serde_json::Value;

async fn step_docs_landing_page_returns_200_html_when_enabled(app: &TestApp) {
    step("docs_landing_page_returns_200_html_when_enabled");

    let response = reqwest::Client::new()
        .get(app.url("/docs"))
        .send()
        .await
        .expect("docs request");
    assert_eq!(response.status(), 200);
    let ctype = response.headers()["content-type"]
        .to_str()
        .expect("content-type")
        .to_owned();
    assert!(
        ctype.starts_with("text/html"),
        "expected an html content-type, got {ctype:?}"
    );
    let body = response.text().await.expect("docs body");
    assert!(
        body.contains("<html"),
        "docs landing page should render html, got {body}"
    );
}

async fn step_openapi_yaml_endpoint_returns_yaml_with_matching_paths(app: &TestApp) {
    step("openapi_yaml_endpoint_returns_yaml_with_matching_paths");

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

async fn step_docs_landing_page_returns_404_when_disabled(app: &TestApp) {
    step("docs_landing_page_returns_404_when_disabled");

    let response = reqwest::Client::new()
        .get(app.url("/docs"))
        .send()
        .await
        .expect("docs request");
    assert_eq!(response.status(), 404);
}

async fn step_openapi_endpoint_returns_404_when_disabled(app: &TestApp) {
    step("openapi_endpoint_returns_404_when_disabled");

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

#[tokio::test]
async fn docs_and_openapi_enabled() {
    // Both surfaces default on; the homes registry gives openapi's path-parity
    // assertion real `/v1/*` routes to compare between the JSON and YAML specs.
    let app = TestApp::spawn_with_homes_registry().await;

    step_docs_landing_page_returns_200_html_when_enabled(&app).await;
    step_openapi_yaml_endpoint_returns_yaml_with_matching_paths(&app).await;
}

#[tokio::test]
async fn docs_and_openapi_disabled() {
    // No registry import: these only assert that the disabled flags gate the
    // routes themselves, which doesn't depend on the registry being populated.
    let app = TestApp::spawn_opts(SpawnOptions {
        docs_enabled: false,
        openapi_enabled: false,
        ..SpawnOptions::default()
    })
    .await;

    step_docs_landing_page_returns_404_when_disabled(&app).await;
    step_openapi_endpoint_returns_404_when_disabled(&app).await;
}
