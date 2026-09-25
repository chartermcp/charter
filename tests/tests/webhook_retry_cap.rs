//! Where the webhook attempt cap is enforced: the HTTP registry plane, the
//! config importer, and the delivery job all draw the line in the same place,
//! so a stored `retryConfig` can never promise retries the queue won't run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, assert_json_api_error};
use kernel::types::limits::{MAX_WEBHOOK_ATTEMPTS, RetryPolicy};
use serde_json::json;
use server::jobs::webhook_delivery::MAX_WEBHOOK_ATTEMPTS as DELIVERY_JOB_CAP;
use uuid::Uuid;

fn webhook_body(max_attempts: u32) -> serde_json::Value {
    json!({
        "name": format!("hook-{}", Uuid::new_v4()),
        "url": "https://hooks.example.test/sink",
        "event_pattern": "records.*",
        "retry_config": {
            "max_attempts": max_attempts,
            "backoff_multiplier": 2.0,
            "initial_delay_ms": 1000,
            "max_delay_ms": 60_000,
        },
    })
}

#[tokio::test]
async fn a_max_attempts_above_the_cap_is_rejected_at_configuration_time() {
    let app = TestApp::spawn().await;
    let admin = app.admin_client().await;

    let response = admin
        .post(app.url("/registry/webhooks"))
        .json(&webhook_body(MAX_WEBHOOK_ATTEMPTS + 1))
        .send()
        .await
        .expect("create webhook");

    let body = assert_json_api_error(response, 422).await;
    let error = &body["errors"][0];
    assert_eq!(error["code"], json!("out_of_range"));
    assert_eq!(
        error["source"]["pointer"],
        json!("/data/attributes/retry_config/max_attempts")
    );
    assert!(
        error["detail"]
            .as_str()
            .unwrap_or_default()
            .contains(&MAX_WEBHOOK_ATTEMPTS.to_string()),
        "the 422 must name the cap the delivery job enforces: {error}"
    );
}

#[tokio::test]
async fn a_max_attempts_at_the_cap_is_accepted() {
    let app = TestApp::spawn().await;
    let admin = app.admin_client().await;

    let response = admin
        .post(app.url("/registry/webhooks"))
        .json(&webhook_body(MAX_WEBHOOK_ATTEMPTS))
        .send()
        .await
        .expect("create webhook");

    assert_eq!(
        response.status().as_u16(),
        201,
        "the cap itself must be accepted: {:?}",
        response.text().await
    );
}

/// The importer and the HTTP validator range-check against one constant, so a
/// policy accepted by one can never be refused by the other.
#[test]
fn the_config_and_http_validators_share_one_attempt_cap() {
    // Asked of the validator the HTTP handler actually runs, rather than
    // comparing the delivery job's ceiling to another spelling of itself: what
    // matters is that the two paths draw the line in the same place.
    let policy = |max_attempts| RetryPolicy {
        max_attempts,
        backoff_multiplier: 2.0,
        initial_delay_ms: 1000,
        max_delay_ms: 60_000,
    };
    assert!(
        policy(DELIVERY_JOB_CAP).violations().is_empty(),
        "the HTTP validator must accept the delivery job's own ceiling"
    );
    assert!(
        !policy(DELIVERY_JOB_CAP + 1).violations().is_empty(),
        "one attempt over the delivery ceiling must be refused"
    );

    let cfg = kernel::registry_config::from_yaml(&format!(
        "webhooks:\n  \
           - name: posts-to-slack\n    \
             url: https://hooks.example.test/charter\n    \
             eventPattern: \"posts.*\"\n    \
             retryConfig:\n      \
               maxAttempts: {}\n      \
               backoffMultiplier: 2\n      \
               initialDelayMs: 1000\n      \
               maxDelayMs: 300000\n",
        MAX_WEBHOOK_ATTEMPTS + 1
    ))
    .expect("parse config");

    let err = cfg
        .validate_webhooks()
        .expect_err("over the shared cap")
        .to_string();
    assert!(
        err.contains(&format!("must be at most {MAX_WEBHOOK_ATTEMPTS}")),
        "{err}"
    );
}
