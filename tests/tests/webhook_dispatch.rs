//! End-to-end coverage for webhook dispatch: a record mutation on the dynamic
//! `/v1/{resource}` plane should enqueue a `webhooks.deliver` job for every
//! enabled webhook whose `event_pattern` matches the event — and skip the rest.
//!
//! We assert on the `queue_jobs` table rather than standing up a worker: the
//! contract under test is "the webhook service dispatched the job", which is
//! the enqueue. Delivery itself is the job's separate responsibility.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::path::PathBuf;

use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

/// Spin up an app on the `homes.yaml` registry with an admin (manages webhooks)
/// and an agent (the only role allowed to create `properties`).
async fn setup() -> (TestApp, reqwest::Client, reqwest::Client) {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;

    let (admin, _) = app
        .signup_with_role(
            "Webhook Admin",
            &format!("admin-{}@example.test", Uuid::new_v4()),
            PASSWORD,
            Some("admin"),
        )
        .await;
    let (agent, _) = app
        .signup_with_role(
            "Agent Smith",
            &format!("agent-{}@example.test", Uuid::new_v4()),
            PASSWORD,
            Some("agent"),
        )
        .await;
    (app, admin, agent)
}

/// Create a webhook via the admin metadata API and return its id.
async fn create_webhook(
    app: &TestApp,
    admin: &reqwest::Client,
    event_pattern: &str,
    enabled: bool,
) -> String {
    let resp = admin
        .post(app.url("/v1/metadata/webhooks"))
        .json(&json!({
            "name": format!("hook-{}", Uuid::new_v4()),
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

/// Create one `properties` record as the agent and return the 201 response.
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

/// Fetch every enqueued `webhooks.deliver` job payload. The test harness's
/// `sqlx` has no `json` feature, so the `jsonb` column is cast to text and
/// reparsed here rather than decoded directly.
async fn delivery_jobs(app: &TestApp) -> Vec<Value> {
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT payload::text FROM queue_jobs WHERE job_type = 'webhooks.deliver'")
            .fetch_all(&app.pool)
            .await
            .expect("query queue_jobs");
    rows.into_iter()
        .map(|(s,)| serde_json::from_str(&s).expect("payload json"))
        .collect()
}

#[tokio::test]
async fn matching_webhook_is_dispatched_on_record_create() {
    let (app, admin, agent) = setup().await;
    let webhook_id = create_webhook(&app, &admin, "properties.*", true).await;

    let resp = create_property(&app, &agent).await;
    assert_eq!(resp.status(), 201, "property create should succeed");

    let jobs = delivery_jobs(&app).await;
    assert_eq!(jobs.len(), 1, "exactly one delivery enqueued: {jobs:?}");
    assert_eq!(jobs[0]["webhook_id"].as_str(), Some(webhook_id.as_str()));
    assert_eq!(jobs[0]["event"].as_str(), Some("properties.created"));
    // The delivered payload is the new record's data.
    assert_eq!(jobs[0]["payload"]["title"].as_str(), Some("Test Listing"));
}

#[tokio::test]
async fn non_matching_pattern_is_not_dispatched() {
    let (app, admin, agent) = setup().await;
    // Pattern targets a different resource, so a `properties.created` event
    // must not match.
    create_webhook(&app, &admin, "orders.*", true).await;

    let resp = create_property(&app, &agent).await;
    assert_eq!(resp.status(), 201);

    assert!(
        delivery_jobs(&app).await.is_empty(),
        "no delivery should be enqueued for a non-matching pattern"
    );
}

#[tokio::test]
async fn disabled_webhook_is_not_dispatched() {
    let (app, admin, agent) = setup().await;
    create_webhook(&app, &admin, "properties.*", false).await;

    let resp = create_property(&app, &agent).await;
    assert_eq!(resp.status(), 201);

    assert!(
        delivery_jobs(&app).await.is_empty(),
        "a disabled webhook must not enqueue a delivery"
    );
}
