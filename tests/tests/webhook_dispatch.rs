//! End-to-end coverage for webhook dispatch: a record mutation on the dynamic
//! `/v1/{resource}` plane should enqueue a `webhooks.deliver` job for every
//! enabled webhook whose `event_pattern` matches the event, and skip the
//! rest. Asserts on the `queue_jobs` table rather than standing up a worker —
//! delivery itself is the job's separate responsibility.
//!
//! All three scenarios chain onto one Postgres container as ordered steps.
//! `delivery_jobs_for` scopes its query by `webhook_id` so each step's
//! assertions are immune to earlier steps' still-enabled webhooks firing on
//! later steps' `create_property` calls.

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
use serde_json::{Value, json};

const PASSWORD: &str = "correct-horse-battery-staple";

/// Spin up an app on the `homes.yaml` registry with an admin (manages webhooks)
/// and an agent (the only role allowed to create `properties`).
async fn setup() -> (TestApp, reqwest::Client, reqwest::Client) {
    let app = TestApp::spawn_with_homes_registry().await;

    let (admin, _) = app
        .signup_with_role(
            "Webhook Admin",
            &unique_email("admin"),
            PASSWORD,
            Some("admin"),
        )
        .await;
    let (agent, _) = app
        .signup_with_role(
            "Agent Smith",
            &unique_email("agent"),
            PASSWORD,
            Some("agent"),
        )
        .await;
    (app, admin, agent)
}

async fn create_webhook(
    app: &TestApp,
    admin: &reqwest::Client,
    event_pattern: &str,
    enabled: bool,
) -> String {
    let resp = admin
        .post(app.url("/v1/metadata/webhooks"))
        .json(&json!({
            "name": format!("hook-{}", uuid::Uuid::new_v4()),
            "url": "https://hooks.example.test/sink",
            "event_pattern": event_pattern,
            "enabled": enabled,
        }))
        .send()
        .await
        .expect("create webhook");
    assert_eq!(
        resp.status(),
        201,
        "webhook create: {:?}",
        resp.text().await
    );
    let body: Value = resp.json().await.expect("webhook json");
    body["data"]["id"].as_str().expect("webhook id").to_owned()
}

async fn create_property(app: &TestApp, agent: &reqwest::Client) -> reqwest::Response {
    agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "Test Listing", "price": 100, "bedrooms": 1,
                    "bathrooms": 1, "property_type": "condo", "status": "active",
                    "address": "1 Main", "city": "Austin", "state": "TX",
                    "zip_code": "78701"
                }
            }
        }))
        .send()
        .await
        .expect("create property")
}

/// Fetch the enqueued `webhooks.deliver` payloads for one webhook. Scoped by
/// `webhook_id` so a chained scenario's earlier webhooks, which keep firing on
/// later steps' record creates, don't leak into this step's assertions. The
/// harness's `sqlx` has no `json` feature, so `jsonb` is cast to text and reparsed.
async fn delivery_jobs_for(app: &TestApp, webhook_id: &str) -> Vec<Value> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT payload::text FROM queue_jobs \
         WHERE job_type = 'webhooks.deliver' AND payload->>'webhook_id' = $1",
    )
    .bind(webhook_id)
    .fetch_all(&app.pool)
    .await
    .expect("query queue_jobs");
    rows.into_iter()
        .map(|(s,)| serde_json::from_str(&s).expect("payload json"))
        .collect()
}

#[tokio::test]
async fn webhook_dispatch_matching_rules() {
    let (app, admin, agent) = setup().await;
    step_matching_webhook_is_dispatched_on_record_create(&app, &admin, &agent).await;
    step_non_matching_pattern_is_not_dispatched(&app, &admin, &agent).await;
    step_disabled_webhook_is_not_dispatched(&app, &admin, &agent).await;
}

async fn step_matching_webhook_is_dispatched_on_record_create(
    app: &TestApp,
    admin: &reqwest::Client,
    agent: &reqwest::Client,
) {
    step("matching_webhook_is_dispatched_on_record_create");
    let webhook_id = create_webhook(app, admin, "properties.*", true).await;

    let resp = create_property(app, agent).await;
    assert_eq!(resp.status(), 201, "property create should succeed");

    let jobs = delivery_jobs_for(app, &webhook_id).await;
    assert_eq!(jobs.len(), 1, "exactly one delivery enqueued: {jobs:?}");
    assert_eq!(jobs[0]["webhook_id"].as_str(), Some(webhook_id.as_str()));
    assert_eq!(jobs[0]["event"].as_str(), Some("properties.created"));
    assert_eq!(jobs[0]["payload"]["title"].as_str(), Some("Test Listing"));
}

async fn step_non_matching_pattern_is_not_dispatched(
    app: &TestApp,
    admin: &reqwest::Client,
    agent: &reqwest::Client,
) {
    step("non_matching_pattern_is_not_dispatched");
    // Pattern targets a different resource, so `properties.created` must not match.
    let webhook_id = create_webhook(app, admin, "orders.*", true).await;

    let resp = create_property(app, agent).await;
    assert_eq!(resp.status(), 201);

    assert!(
        delivery_jobs_for(app, &webhook_id).await.is_empty(),
        "no delivery should be enqueued for a non-matching pattern"
    );
}

async fn step_disabled_webhook_is_not_dispatched(
    app: &TestApp,
    admin: &reqwest::Client,
    agent: &reqwest::Client,
) {
    step("disabled_webhook_is_not_dispatched");
    let webhook_id = create_webhook(app, admin, "properties.*", false).await;

    let resp = create_property(app, agent).await;
    assert_eq!(resp.status(), 201);

    assert!(
        delivery_jobs_for(app, &webhook_id).await.is_empty(),
        "a disabled webhook must not enqueue a delivery"
    );
}
