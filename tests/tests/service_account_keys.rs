//! HTTP-level tests for service accounts as API-key owners: a machine
//! identity has its own role, survives its creator leaving, and does not
//! match row filters scoped to a human owner.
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
/// account with that role can drive the resource surface with no user involved.
async fn step_a_service_account_key_authenticates_and_takes_its_own_role(app: &TestApp) {
    step("a_service_account_key_authenticates_and_takes_its_own_role");
    let account_id = app.create_service_account("ci", "agent").await;
    let key = app.service_account_key(account_id).await;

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

/// `whoami` discriminates on `data.type`, so a caller can tell whether the
/// credential it holds is a person's or a machine's. The full response shape
/// (name/description/role/roles, no email) is covered by the unit tests
/// alongside `whoami_document`; this just checks the HTTP contract.
async fn step_whoami_resolves_a_service_account(app: &TestApp) {
    step("whoami_resolves_a_service_account");
    let account_id = app.create_service_account("reporter", "agent").await;
    let key = app.service_account_key(account_id).await;

    let response = app
        .client
        .get(app.url("/api/auth/whoami"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["data"]["type"], "serviceAccount");
}

/// Uses two keys because a resolved bearer is cached for 60s: reusing one key for both the
/// precondition and the assertion would only prove the cache still holds, not that the
/// disabled check works. The second key is only used after the disable, so it hits the real
/// database path — the same cache is why a disable can take up to 60s to stop a key already
/// in flight, which is what the CLI tells the operator.
async fn step_disabling_a_service_account_stops_its_keys(app: &TestApp) {
    step("disabling_a_service_account_stops_its_keys");
    let account_id = app.create_service_account("revocable", "agent").await;
    let warm_key = app.service_account_key(account_id).await;
    let cold_key = app.service_account_key(account_id).await;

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

    app.set_service_account_disabled(account_id, true).await;

    // `/v1/{resource}` degrades an unresolvable principal to anonymous, and
    // `properties` disallows anonymous access, so this lands on 401.
    let after = app
        .client
        .get(app.url("/v1/properties"))
        .bearer_auth(&cold_key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        after.status(),
        401,
        "a disabled service account's key must stop authenticating"
    );
}

/// Deleting the account cascades to its keys, so no row is left pointing at a
/// vanished owner.
async fn step_deleting_a_service_account_cascades_to_its_keys(app: &TestApp) {
    step("deleting_a_service_account_cascades_to_its_keys");
    let account_id = app.create_service_account("doomed", "agent").await;
    let _key = app.service_account_key(account_id).await;

    let before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_api_keys WHERE service_account_id = $1")
            .bind(account_id)
            .fetch_one(&app.pool)
            .await
            .expect("count keys");
    assert_eq!(before, 1);

    sqlx::query("DELETE FROM metadata_service_accounts WHERE id = $1")
        .bind(account_id)
        .execute(&app.pool)
        .await
        .expect("delete account");

    let after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metadata_api_keys WHERE service_account_id = $1")
            .bind(account_id)
            .fetch_one(&app.pool)
            .await
            .expect("count keys");
    assert_eq!(after, 0, "keys should cascade with their owner");
}

/// The database, not application code, is what guarantees a key has exactly one
/// owner. Both violations are rejected.
async fn step_the_database_rejects_a_key_with_zero_or_two_owners(app: &TestApp) {
    step("the_database_rejects_a_key_with_zero_or_two_owners");
    let account_id = app.create_service_account("arc", "agent").await;
    let (_client, user_id) = app
        .signup_with_role("Arc", &unique_email("arc"), "correct-horse-battery", None)
        .await;

    let orphan =
        sqlx::query("INSERT INTO metadata_api_keys (token_prefix, token_hash) VALUES ($1, $2)")
            .bind("sna_aa")
            .bind(Uuid::new_v4().to_string())
            .execute(&app.pool)
            .await;
    assert!(orphan.is_err(), "a key with no owner must be rejected");

    let both = sqlx::query(
        "INSERT INTO metadata_api_keys (token_prefix, token_hash, user_id, service_account_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind("sna_bb")
    .bind(Uuid::new_v4().to_string())
    .bind(user_id)
    .bind(account_id)
    .execute(&app.pool)
    .await;
    assert!(both.is_err(), "a key with two owners must be rejected");
}

/// A permission scoped to `claim: "id"` means "rows belonging to the acting user". A
/// service account has no user id, so the filter never matches — access is denied even
/// though the service account is precisely the identity that owns the row.
///
/// Asserted through `delete`, since `load_writable_row` is the only path that currently
/// evaluates `ctx.filters`.
///
/// Registers the resource as `notes_scoped_a`, a name not requested earlier in this
/// scenario, so the `ResourceCache` is cold and the direct-DB registration below is safe.
async fn step_a_service_account_fails_closed_against_an_owner_scoped_permission(app: &TestApp) {
    step("a_service_account_fails_closed_against_an_owner_scoped_permission");
    let account_id = app.create_service_account("scoped", "agent").await;
    let key = app.service_account_key(account_id).await;
    let row_id = app
        .register_owner_scoped_resource("notes_scoped_a", "agent", "id", account_id)
        .await;

    // `index`/`show` must apply the same row-filter as the write path: the
    // row exists, but claim `id` can't resolve for a service account, so it
    // must be invisible to both, not just unreachable via delete.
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
        "an unresolvable claim must filter the row out of the list, not just error: {list_body}"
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
        "claim `id` must not resolve for a service account, so the row is unreachable"
    );

    let still_there: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes_scoped_a WHERE id = $1")
        .bind(row_id)
        .fetch_one(&app.pool)
        .await
        .expect("count rows");
    assert_eq!(still_there, 1, "the row must survive the rejected delete");
}

/// The escape hatch that makes the rule above workable: scope the permission to
/// `service_account_id` and the same caller reaches its own row.
///
/// Registers the resource as `notes_scoped_b`, distinct from every resource name
/// requested earlier in the scenario, so the `ResourceCache` is cold here too.
async fn step_a_service_account_matches_a_permission_scoped_to_its_own_claim(app: &TestApp) {
    step("a_service_account_matches_a_permission_scoped_to_its_own_claim");
    let account_id = app.create_service_account("scoped_b", "agent").await;
    let key = app.service_account_key(account_id).await;
    let row_id = app
        .register_owner_scoped_resource("notes_scoped_b", "agent", "service_account_id", account_id)
        .await;

    let list_response = app
        .client
        .get(app.url("/v1/notes_scoped_b"))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(list_response.status(), 200);
    let list_body: Value = list_response.json().await.expect("list body is JSON");
    let row_id_str = row_id.to_string();
    let listed = list_body["data"]
        .as_array()
        .expect("data is an array")
        .iter()
        .any(|r| r["id"].as_str() == Some(row_id_str.as_str()));
    assert!(
        listed,
        "claim `service_account_id` should resolve and the row should be listed: {list_body}"
    );

    let show_response = app
        .client
        .get(app.url(&format!("/v1/notes_scoped_b/{row_id}")))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");
    assert_eq!(
        show_response.status(),
        200,
        "claim `service_account_id` should resolve and match the row on show, too"
    );

    let response = app
        .client
        .delete(app.url(&format!("/v1/notes_scoped_b/{row_id}")))
        .bearer_auth(&key)
        .send()
        .await
        .expect("request completes");

    assert_eq!(
        response.status(),
        204,
        "claim `service_account_id` should resolve and match the row"
    );
}

#[tokio::test]
async fn service_account_key_lifecycle() {
    let app = TestApp::spawn_with_homes_registry().await;

    step_a_service_account_key_authenticates_and_takes_its_own_role(&app).await;
    step_whoami_resolves_a_service_account(&app).await;
    step_disabling_a_service_account_stops_its_keys(&app).await;
    step_deleting_a_service_account_cascades_to_its_keys(&app).await;
    step_the_database_rejects_a_key_with_zero_or_two_owners(&app).await;
    step_a_service_account_fails_closed_against_an_owner_scoped_permission(&app).await;
    step_a_service_account_matches_a_permission_scoped_to_its_own_claim(&app).await;
}
