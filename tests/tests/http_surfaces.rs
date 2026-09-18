//! Wire-level coverage for the `/docs` site, the `OpenAPI` spec endpoints
//! (`/openapi.json`, `/openapi.yaml`), and the LLM discovery endpoints
//! (`/llms.txt`, `/llms-full.txt`): that `docs_enabled`/`openapi_enabled`/
//! `llms_enabled` actually gate their routes, and that the enabled routes
//! render correctly (docs as HTML, openapi with JSON/YAML content negotiation
//! and matching paths, llms as plain-text Markdown). Spec and page content
//! themselves are out of scope — covered at the unit level in
//! `crates/openapi/src/spec.rs` and `crates/docs`.
//!
//! Also covers the `server::harden` layers (security headers, CORS) applied
//! outermost around every route.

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

async fn step_llms_txt_returns_markdown_when_enabled(app: &TestApp) {
    step("llms_txt_returns_markdown_when_enabled");

    let response = reqwest::Client::new()
        .get(app.url("/llms.txt"))
        .send()
        .await
        .expect("llms.txt request");
    assert_eq!(response.status(), 200);
    let ctype = response.headers()["content-type"]
        .to_str()
        .expect("content-type")
        .to_owned();
    assert!(
        ctype.starts_with("text/plain"),
        "expected text/plain content-type, got {ctype:?}"
    );
    let body = response.text().await.expect("llms.txt body");
    assert!(
        body.starts_with("# Charter Test\n"),
        "llms.txt should start with the display-name H1, got {body}"
    );
    assert!(
        body.contains("application/vnd.api+json"),
        "llms.txt should mention the JSON:API media type"
    );
    assert!(
        body.contains("properties"),
        "llms.txt should list a homes-registry resource, got {body}"
    );
    assert!(
        body.contains("/llms-full.txt"),
        "llms.txt should link to the full guide"
    );
}

async fn step_llms_full_returns_resource_guide_when_enabled(app: &TestApp) {
    step("llms_full_returns_resource_guide_when_enabled");

    let response = reqwest::Client::new()
        .get(app.url("/llms-full.txt"))
        .send()
        .await
        .expect("llms-full.txt request");
    assert_eq!(response.status(), 200);
    let body = response.text().await.expect("llms-full.txt body");
    assert!(
        body.contains("# Charter Test"),
        "llms-full.txt should include the display name"
    );
    assert!(
        body.contains("properties"),
        "llms-full.txt should document the properties resource, got {body}"
    );
    assert!(
        body.contains("/v1/properties"),
        "llms-full.txt should include resource paths"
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

async fn step_security_headers_are_present(app: &TestApp) {
    step("security_headers_are_present");

    let response = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .send()
        .await
        .expect("openapi.json request");

    let headers = response.headers();
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers.get("x-frame-options").and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    let csp = headers
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        csp.contains("frame-ancestors 'none'"),
        "expected frame-ancestors 'none' in the CSP, got {csp:?}"
    );
    assert!(
        headers.get("referrer-policy").is_some(),
        "expected a referrer-policy header"
    );
}

async fn step_cors_headers_absent_without_a_trusted_origin(app: &TestApp) {
    step("cors_headers_absent_without_a_trusted_origin");

    // No `trusted_origins` configured for this app, so even a well-formed
    // cross-origin `Origin` header should get no CORS headers back — the
    // browser then enforces same-origin on its own.
    let response = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .expect("cross-origin request");

    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "an untrusted origin should get no CORS headers"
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

async fn step_llms_endpoints_return_404_when_disabled(app: &TestApp) {
    step("llms_endpoints_return_404_when_disabled");

    let index = reqwest::Client::new()
        .get(app.url("/llms.txt"))
        .send()
        .await
        .expect("llms.txt request");
    assert_eq!(index.status(), 404);

    let full = reqwest::Client::new()
        .get(app.url("/llms-full.txt"))
        .send()
        .await
        .expect("llms-full.txt request");
    assert_eq!(full.status(), 404);
}

#[tokio::test]
async fn docs_and_openapi_enabled() {
    // Surfaces default on; the homes registry gives openapi's path-parity
    // assertion real `/v1/*` routes and llms a known resource to mention.
    let app = TestApp::spawn_with_homes_registry().await;

    step_docs_landing_page_returns_200_html_when_enabled(&app).await;
    step_llms_txt_returns_markdown_when_enabled(&app).await;
    step_llms_full_returns_resource_guide_when_enabled(&app).await;
    step_openapi_yaml_endpoint_returns_yaml_with_matching_paths(&app).await;
    step_security_headers_are_present(&app).await;
    step_cors_headers_absent_without_a_trusted_origin(&app).await;
}

#[tokio::test]
async fn cors_reflects_only_a_trusted_origin() {
    let trusted = "https://app.example.com";
    let app = TestApp::spawn_with(|config| {
        config.trusted_origins = vec![trusted.to_owned()];
    })
    .await;

    let allowed = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .header("Origin", trusted)
        .send()
        .await
        .expect("trusted-origin request");
    assert_eq!(
        allowed
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(trusted),
        "a trusted origin should be echoed back"
    );
    assert_eq!(
        allowed
            .headers()
            .get("access-control-allow-credentials")
            .and_then(|v| v.to_str().ok()),
        Some("true"),
        "sessions ride on cookies, so credentialed CORS must be allowed"
    );

    let denied = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .header("Origin", "https://not-trusted.example")
        .send()
        .await
        .expect("untrusted-origin request");
    assert!(
        denied
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "an origin outside the trusted list should get no CORS headers"
    );
}

#[tokio::test]
async fn docs_and_openapi_disabled() {
    // No registry import: these only assert that the disabled flags gate the
    // routes themselves, which doesn't depend on the registry being populated.
    let app = TestApp::spawn_opts(SpawnOptions {
        docs_enabled: false,
        openapi_enabled: false,
        llms_enabled: false,
        ..SpawnOptions::default()
    })
    .await;

    step_docs_landing_page_returns_404_when_disabled(&app).await;
    step_openapi_endpoint_returns_404_when_disabled(&app).await;
    step_llms_endpoints_return_404_when_disabled(&app).await;
}
