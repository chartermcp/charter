//! End-to-end tests for the read-only ledger HTTP API mounted at
//! `/v1/metadata/ledger`: admin-guarded, paginated, and filterable by `action`
//! and `subject`. Records are seeded in-process via `Ledger::append` (there
//! are no write endpoints), then read back over HTTP as an admin.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::TestApp;
use ledger::{AppendRecord, Entity, Ledger, PostgresLedger};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

fn user(kind: &str, id: &str) -> Entity {
    Entity {
        kind: kind.to_owned(),
        id: id.to_owned(),
        label: None,
    }
}

/// Spawn an app, seed three audit records, and return the app, an admin
/// client, and the id of the `subscription.created` record.
async fn setup() -> (TestApp, reqwest::Client, Uuid) {
    let app = TestApp::spawn().await;
    let ledger = PostgresLedger::new(app.pool.clone());

    ledger
        .append(AppendRecord {
            action: "order.paid".to_owned(),
            subject: Some(user("user", "1")),
            data: Some(json!({ "amount": 100 })),
            ..Default::default()
        })
        .await
        .expect("seed order.paid #1");
    ledger
        .append(AppendRecord {
            action: "order.paid".to_owned(),
            subject: Some(user("user", "2")),
            data: Some(json!({ "amount": 200 })),
            ..Default::default()
        })
        .await
        .expect("seed order.paid #2");
    let sub = ledger
        .append(AppendRecord {
            action: "subscription.created".to_owned(),
            subject: Some(user("user", "1")),
            ..Default::default()
        })
        .await
        .expect("seed subscription.created");

    let admin = app.admin_client().await;
    (app, admin, sub.id)
}

async fn get(app: &TestApp, admin: &reqwest::Client, path: &str) -> (u16, Value) {
    let response = admin
        .get(app.url(path))
        .send()
        .await
        .expect("request completes");
    let status = response.status().as_u16();
    let body: Value = response.json().await.expect("json body");
    (status, body)
}

#[tokio::test]
async fn healthz_answers_without_credentials() {
    // The liveness probe sits outside every auth/resource layer.
    let app = TestApp::spawn().await;

    let resp = app
        .client
        .get(app.url("/healthz"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.text().await.expect("body"), "ok");
}

#[tokio::test]
async fn readyz_reports_ready_when_db_reachable() {
    let app = TestApp::spawn().await;

    let resp = app
        .client
        .get(app.url("/readyz"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.text().await.expect("body"), "ready");
}

#[tokio::test]
async fn index_lists_all_records_with_pagination_meta() {
    let (app, admin, _sub) = setup().await;

    let (status, body) = get(&app, &admin, "/v1/metadata/ledger").await;
    assert_eq!(status, 200, "admin index should be 200: {body:?}");
    assert_eq!(body["data"].as_array().expect("data array").len(), 3);
    assert_eq!(body["meta"]["total"], 3);
    assert_eq!(body["meta"]["limit"], 100);
    assert_eq!(body["meta"]["offset"], 0);
    assert_eq!(body["meta"]["pages"], 1);
    assert_eq!(body["data"][0]["type"], "ledger");
}

#[tokio::test]
async fn index_filters_by_action_and_subject() {
    let (app, admin, _sub) = setup().await;

    let (_s, by_action) = get(&app, &admin, "/v1/metadata/ledger?action=order.paid").await;
    assert_eq!(by_action["data"].as_array().expect("data").len(), 2);
    assert_eq!(by_action["meta"]["total"], 2);

    let (_s, by_subject) = get(
        &app,
        &admin,
        "/v1/metadata/ledger?subject_type=user&subject_id=1",
    )
    .await;
    assert_eq!(by_subject["data"].as_array().expect("data").len(), 2);
    assert_eq!(by_subject["meta"]["total"], 2);

    let (_s, both) = get(
        &app,
        &admin,
        "/v1/metadata/ledger?action=order.paid&subject_id=1",
    )
    .await;
    assert_eq!(both["data"].as_array().expect("data").len(), 1);
}

#[tokio::test]
async fn index_paginates_with_limit_and_offset() {
    let (app, admin, _sub) = setup().await;

    let (status, page) = get(&app, &admin, "/v1/metadata/ledger?_limit=1&_offset=0").await;
    assert_eq!(status, 200);
    assert_eq!(page["data"].as_array().expect("data").len(), 1);
    assert_eq!(page["meta"]["limit"], 1);
    assert_eq!(page["meta"]["total"], 3, "total ignores the page limit");
    assert_eq!(page["meta"]["pages"], 3);
    assert_eq!(page["meta"]["currentPage"], 1);
}

#[tokio::test]
async fn show_returns_a_record_or_404() {
    let (app, admin, sub) = setup().await;

    let (status, body) = get(&app, &admin, &format!("/v1/metadata/ledger/{sub}")).await;
    assert_eq!(status, 200, "show should be 200: {body:?}");
    assert_eq!(body["data"]["id"], sub.to_string());
    assert_eq!(body["data"]["attributes"]["action"], "subscription.created");

    let (missing, _body) = get(
        &app,
        &admin,
        &format!("/v1/metadata/ledger/{}", Uuid::new_v4()),
    )
    .await;
    assert_eq!(missing, 404, "unknown id should be 404");
}

#[tokio::test]
async fn index_requires_admin() {
    let app = TestApp::spawn().await;
    let (member, _id) = app
        .signup_with_role(
            "Plain Member",
            &format!("member-{}@example.test", Uuid::new_v4()),
            PASSWORD,
            None,
        )
        .await;

    let response = member
        .get(app.url("/v1/metadata/ledger"))
        .send()
        .await
        .expect("request completes");
    // 401, not 403: a data-plane credential isn't an under-privileged operator,
    // it's no operator at all, and the control plane doesn't distinguish
    // "unknown" from "not permitted" in its responses.
    assert_eq!(
        response.status().as_u16(),
        401,
        "a data-plane session must not reach the ledger plane"
    );
}

#[tokio::test]
async fn index_rejects_anonymous_with_401() {
    // The `ledger` plane shares `require_admin` with `/v1/metadata/resources`,
    // but nothing else probes the ledger route's own anonymous-401 case.
    let app = TestApp::spawn().await;

    let response = reqwest::Client::new()
        .get(app.url("/v1/metadata/ledger"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status().as_u16(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}
