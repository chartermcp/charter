//! Wire-level coverage for the docs site (`/docs`): that `Server::run`'s
//! `docs_enabled` toggle actually gates the route, and that the enabled page
//! renders as HTML. Content itself (nav, resource reference) is out of scope —
//! `crates/docs` has no test suite of its own yet, so this only proves the
//! router is reachable, the way `openapi.rs` proves `openapi_enabled` does.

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

#[tokio::test]
async fn docs_landing_page_returns_200_html_when_enabled() {
    let app = TestApp::spawn_with_homes_registry().await;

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

#[tokio::test]
async fn docs_landing_page_returns_404_when_disabled() {
    // No registry import: this only asserts that the disabled flag gates the
    // docs route itself, which doesn't depend on the registry being populated.
    let app = TestApp::spawn_opts(SpawnOptions {
        docs_enabled: false,
        ..SpawnOptions::default()
    })
    .await;

    let response = reqwest::Client::new()
        .get(app.url("/docs"))
        .send()
        .await
        .expect("docs request");
    assert_eq!(response.status(), 404);
}
