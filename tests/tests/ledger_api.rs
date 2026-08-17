//! End-to-end coverage for the read-only ledger HTTP API mounted at
//! `/v1/metadata/ledger`: admin-guarded, paginated, and filterable by `action`
//! and `subject`. Records are seeded in-process via `Ledger::append` (there
//! are no write endpoints), then read back over HTTP as an admin.
//!
//! Every scenario chains off one shared `TestApp`/Postgres container, so the
//! seed step gives each group of records its own `subject_id` (or, where
//! `subject_id` would collide, its own `action`) and every list/pagination
//! assertion filters down to that group rather than relying on the table's
//! total row count.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, step, unique_email};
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

/// The seeded fixtures every list/filter/show step reads back, plus the
/// admin client used to do it.
struct Seeded {
    admin: reqwest::Client,
    /// Id of the `subject_id=ledger-list` group's `ledger.demo.c` record, for
    /// the show-by-id step.
    list_demo_c_id: Uuid,
}

/// Seed two independent record groups so every downstream step can filter
/// down to exactly its own rows on a shared app:
///
/// - `subject_id=ledger-list` (3 records, distinct `ledger.demo.*` actions):
///   backs the plain list/pagination-meta assertions.
/// - `subject_id=ledger-filter-{1,2}` with real `order.paid` /
///   `subscription.created` actions: backs the action+subject filter
///   combinations, which need overlapping actions across two subjects.
async fn seed(app: &TestApp) -> Seeded {
    let ledger = PostgresLedger::new(app.pool.clone());

    ledger
        .append(AppendRecord {
            action: "ledger.demo.a".to_owned(),
            subject: Some(user("user", "ledger-list")),
            data: Some(json!({ "amount": 100 })),
            ..Default::default()
        })
        .await
        .expect("seed ledger.demo.a");
    ledger
        .append(AppendRecord {
            action: "ledger.demo.b".to_owned(),
            subject: Some(user("user", "ledger-list")),
            data: Some(json!({ "amount": 200 })),
            ..Default::default()
        })
        .await
        .expect("seed ledger.demo.b");
    let demo_c = ledger
        .append(AppendRecord {
            action: "ledger.demo.c".to_owned(),
            subject: Some(user("user", "ledger-list")),
            ..Default::default()
        })
        .await
        .expect("seed ledger.demo.c");

    ledger
        .append(AppendRecord {
            action: "order.paid".to_owned(),
            subject: Some(user("user", "ledger-filter-1")),
            data: Some(json!({ "amount": 100 })),
            ..Default::default()
        })
        .await
        .expect("seed order.paid #1");
    ledger
        .append(AppendRecord {
            action: "order.paid".to_owned(),
            subject: Some(user("user", "ledger-filter-2")),
            data: Some(json!({ "amount": 200 })),
            ..Default::default()
        })
        .await
        .expect("seed order.paid #2");
    ledger
        .append(AppendRecord {
            action: "subscription.created".to_owned(),
            subject: Some(user("user", "ledger-filter-1")),
            ..Default::default()
        })
        .await
        .expect("seed subscription.created");

    let admin = app.admin_client().await;
    Seeded {
        admin,
        list_demo_c_id: demo_c.id,
    }
}

async fn get(app: &TestApp, client: &reqwest::Client, path: &str) -> (u16, Value) {
    let response = client
        .get(app.url(path))
        .send()
        .await
        .expect("request completes");
    let status = response.status().as_u16();
    let body: Value = response.json().await.expect("json body");
    (status, body)
}

async fn step_healthz_answers_without_credentials(app: &TestApp) {
    step("healthz_answers_without_credentials");
    // The liveness probe sits outside every auth/resource layer.
    let resp = app
        .client
        .get(app.url("/healthz"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.text().await.expect("body"), "ok");
}

async fn step_readyz_reports_ready_when_db_reachable(app: &TestApp) {
    step("readyz_reports_ready_when_db_reachable");
    let resp = app
        .client
        .get(app.url("/readyz"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.text().await.expect("body"), "ready");
}

async fn step_index_rejects_anonymous_with_401(app: &TestApp) {
    step("index_rejects_anonymous_with_401");
    // The `ledger` plane shares `require_admin` with `/v1/metadata/resources`,
    // but nothing else probes the ledger route's own anonymous-401 case.
    let response = reqwest::Client::new()
        .get(app.url("/v1/metadata/ledger"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status().as_u16(), 401);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unauthorized"));
}

async fn step_index_requires_admin(app: &TestApp) {
    step("index_requires_admin");
    // Pins `require_admin` over the ledger mount, which is distinct wiring
    // from the registry mount's own admin gate.
    let (member, _id) = app
        .signup_with_role("Plain Member", &unique_email("member"), PASSWORD, None)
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

async fn step_index_lists_all_records_with_pagination_meta(app: &TestApp, admin: &reqwest::Client) {
    step("index_lists_all_records_with_pagination_meta");
    let (status, body) = get(app, admin, "/v1/metadata/ledger?subject_id=ledger-list").await;
    assert_eq!(status, 200, "admin index should be 200: {body:?}");
    assert_eq!(body["data"].as_array().expect("data array").len(), 3);
    assert_eq!(body["meta"]["total"], 3);
    assert_eq!(body["meta"]["limit"], 100);
    assert_eq!(body["meta"]["offset"], 0);
    assert_eq!(body["meta"]["pages"], 1);
    assert_eq!(body["data"][0]["type"], "ledger");
}

async fn step_index_filters_by_action_and_subject(app: &TestApp, admin: &reqwest::Client) {
    step("index_filters_by_action_and_subject");

    let (_s, by_action) = get(app, admin, "/v1/metadata/ledger?action=order.paid").await;
    assert_eq!(by_action["data"].as_array().expect("data").len(), 2);
    assert_eq!(by_action["meta"]["total"], 2);

    let (_s, by_subject) = get(
        app,
        admin,
        "/v1/metadata/ledger?subject_type=user&subject_id=ledger-filter-1",
    )
    .await;
    assert_eq!(by_subject["data"].as_array().expect("data").len(), 2);
    assert_eq!(by_subject["meta"]["total"], 2);

    let (_s, both) = get(
        app,
        admin,
        "/v1/metadata/ledger?action=order.paid&subject_id=ledger-filter-1",
    )
    .await;
    assert_eq!(both["data"].as_array().expect("data").len(), 1);
}

async fn step_index_paginates_with_limit_and_offset(app: &TestApp, admin: &reqwest::Client) {
    step("index_paginates_with_limit_and_offset");
    let (status, page) = get(
        app,
        admin,
        "/v1/metadata/ledger?subject_id=ledger-list&_limit=1&_offset=0",
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(page["data"].as_array().expect("data").len(), 1);
    assert_eq!(page["meta"]["limit"], 1);
    assert_eq!(
        page["meta"]["total"], 3,
        "total ignores the page limit, but stays scoped to this group's filter"
    );
    assert_eq!(page["meta"]["pages"], 3);
    assert_eq!(page["meta"]["currentPage"], 1);
}

async fn step_show_returns_a_record_or_404(app: &TestApp, admin: &reqwest::Client, id: Uuid) {
    step("show_returns_a_record_or_404");
    let (status, body) = get(app, admin, &format!("/v1/metadata/ledger/{id}")).await;
    assert_eq!(status, 200, "show should be 200: {body:?}");
    assert_eq!(body["data"]["id"], id.to_string());
    assert_eq!(body["data"]["attributes"]["action"], "ledger.demo.c");

    let (missing, _body) = get(
        app,
        admin,
        &format!("/v1/metadata/ledger/{}", Uuid::new_v4()),
    )
    .await;
    assert_eq!(missing, 404, "unknown id should be 404");
}

#[tokio::test]
async fn ledger_api_surface() {
    let app = TestApp::spawn().await;
    let seeded = seed(&app).await;

    step_healthz_answers_without_credentials(&app).await;
    step_readyz_reports_ready_when_db_reachable(&app).await;
    step_index_rejects_anonymous_with_401(&app).await;
    step_index_requires_admin(&app).await;
    step_index_lists_all_records_with_pagination_meta(&app, &seeded.admin).await;
    step_index_filters_by_action_and_subject(&app, &seeded.admin).await;
    step_index_paginates_with_limit_and_offset(&app, &seeded.admin).await;
    step_show_returns_a_record_or_404(&app, &seeded.admin, seeded.list_demo_c_id).await;
}
