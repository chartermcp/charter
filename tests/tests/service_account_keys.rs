//! HTTP-level tests for service accounts as API-key owners: a machine
//! identity is a user with no way to sign in, so it takes its own role, is
//! disabled by a ban, and takes its keys with it when deleted.
//!
//! Chained into one scenario against a single `TestApp` so the suite pays for
//! one Postgres testcontainer instead of one per assertion.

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
use serde_json::Value;
use uuid::Uuid;

/// The `homes` fixture grants the `agent` role read access, so a service
/// account with that role can drive the resource surface with no human signed in.
async fn step_a_service_account_key_authenticates_and_takes_its_own_role(app: &TestApp) {
    step("a_service_account_key_authenticates_and_takes_its_own_role");
    let user_id = app
        .create_service_account("ci", &unique_email("ci"), "agent")
        .await;
    let key = app.service_account_key(user_id).await;

    let response = app
        .client
        .get(app.url("/v1/properties"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        200,
        "a service-account key should authenticate on its own role"
    );
}

/// There is one kind of principal now, so a machine identity reports as a user
/// like any other credential holder.
async fn step_whoami_reports_a_service_account_as_a_user(app: &TestApp) {
    step("whoami_reports_a_service_account_as_a_user");
    let email = unique_email("reporter");
    let user_id = app
        .create_service_account("reporter", &email, "agent")
        .await;
    let key = app.service_account_key(user_id).await;

    let response = app
        .client
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], "user");
    assert_eq!(body["data"]["id"], user_id.to_string());
    assert_eq!(body["data"]["attributes"]["email"], email);
}

/// Uses two keys because a resolved bearer is cached for 60s: reusing one key for both the
/// precondition and the assertion would only prove the cache still holds, not that the
/// ban check works. The second key is only used after the ban, so it hits the real
/// database path.
async fn step_banning_a_service_account_stops_its_keys(app: &TestApp) {
    step("banning_a_service_account_stops_its_keys");
    let user_id = app
        .create_service_account("revocable", &unique_email("revocable"), "agent")
        .await;
    let warm_key = app.service_account_key(user_id).await;
    let cold_key = app.service_account_key(user_id).await;

    let before = app
        .client
        .get(app.url("/v1/properties"))
        .bearer_auth(&warm_key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        before.status(),
        200,
        "precondition: the account's keys work"
    );

    app.set_user_banned(user_id, true).await;

    // A ban is a hard refusal, not an unresolvable credential, so it is 403
    // rather than the 401 an anonymous caller gets.
    let after = app
        .client
        .get(app.url("/v1/properties"))
        .bearer_auth(&cold_key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        after.status(),
        403,
        "a banned service account's key must stop authenticating"
    );
}

/// Deleting the account cascades to its keys, so no row is left pointing at a
/// vanished owner.
async fn step_deleting_a_service_account_cascades_to_its_keys(app: &TestApp) {
    step("deleting_a_service_account_cascades_to_its_keys");
    let user_id = app
        .create_service_account("doomed", &unique_email("doomed"), "agent")
        .await;
    let _key = app.service_account_key(user_id).await;

    let before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_api_keys WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .expect("count keys");
    assert_eq!(before, 1);

    sqlx::query("DELETE FROM metadata_users WHERE id = $1")
        .bind(user_id)
        .execute(&app.pool)
        .await
        .expect("delete account");

    let after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_api_keys WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&app.pool)
            .await
            .expect("count keys");
    assert_eq!(after, 0, "keys should cascade with their owner");
}

/// The database, not application code, is what guarantees a key has an owner:
/// `user_id` is NOT NULL.
async fn step_rejects_a_key_with_no_owner(app: &TestApp) {
    step("rejects_a_key_with_no_owner");

    let orphan =
        sqlx::query("INSERT INTO metadata_api_keys (token_prefix, token_hash) VALUES ($1, $2)")
            .bind("crt_aa")
            .bind(Uuid::new_v4().to_string())
            .execute(&app.pool)
            .await;

    assert!(orphan.is_err(), "a key with no owner must be rejected");
}

/// `service_account_id` was a real claim before machine identities became
/// users. A permission that still names it must resolve to nothing and hide
/// every row, rather than matching them all.
///
/// Asserted through list, show, and delete, since `load_writable_row` is the
/// only path that evaluates `ctx.filters` on a write.
///
/// Registers the resource under a name not requested earlier in this scenario,
/// so the `ResourceCache` is cold and the direct-DB registration below is safe.
async fn step_rejects_a_permission_filter_naming_the_removed_service_account_claim(app: &TestApp) {
    step("rejects_a_permission_filter_naming_the_removed_service_account_claim");
    let user_id = app
        .create_service_account("scoped", &unique_email("scoped"), "agent")
        .await;
    let key = app.service_account_key(user_id).await;
    let row_id = app
        .register_owner_scoped_resource("notes_scoped_a", "agent", "service_account_id", user_id)
        .await;

    let list_response = app
        .client
        .get(app.url("/v1/notes_scoped_a"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(list_response.status(), 200, "list itself is permitted");
    let list_body: Value = list_response.json().await.expect("list body is JSON");
    assert_eq!(
        list_body["data"].as_array().map(Vec::len),
        Some(0),
        "an unknown claim must filter the row out of the list, not just error: {list_body}"
    );

    let show_response = app
        .client
        .get(app.url(&format!("/v1/notes_scoped_a/{row_id}")))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        show_response.status(),
        404,
        "same fail-closed rule as delete: exists but isn't yours reads as not found"
    );

    let response = app
        .client
        .delete(app.url(&format!("/v1/notes_scoped_a/{row_id}")))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    // 404 rather than 403: "exists but isn't yours" would itself be a leak.
    assert_eq!(
        response.status(),
        404,
        "an unknown claim must not resolve, so the row is unreachable"
    );

    let still_there: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes_scoped_a WHERE id = $1")
        .bind(row_id)
        .fetch_one(&app.pool)
        .await
        .expect("count rows");
    assert_eq!(still_there, 1, "the row must survive the rejected delete");
}

#[tokio::test]
async fn service_account_key_lifecycle() {
    let app = TestApp::spawn_with_homes_registry().await;

    step_a_service_account_key_authenticates_and_takes_its_own_role(&app).await;
    step_whoami_reports_a_service_account_as_a_user(&app).await;
    step_banning_a_service_account_stops_its_keys(&app).await;
    step_deleting_a_service_account_cascades_to_its_keys(&app).await;
    step_rejects_a_key_with_no_owner(&app).await;
    step_rejects_a_permission_filter_naming_the_removed_service_account_claim(&app).await;
}
