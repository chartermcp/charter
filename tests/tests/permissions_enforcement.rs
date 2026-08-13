//! Proves `crates/server/src/services/resource/filters.rs`'s `pick_permission`
//! — today only unit-tested in isolation — behaves the same way across a real
//! HTTP request cycle: a matching `(role, action)` permission grants access,
//! anything else 403s.
//!
//! The 60s resource-metadata cache (`server::middleware::resource_cache`)
//! shapes how each scenario mutates state, exactly as
//! `metadata_cache.rs` establishes: permissions seeded directly via
//! `db::Permissions` *before* any request touches the resource are safe
//! (nothing is cached yet), but a mutation made *between* two requests on the
//! same resource must go through the admin HTTP endpoint, since only that
//! path calls `state.resource_cache().invalidate_all()`. No sleeping, no
//! fresh app per case.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::sync::Arc;

use db::{CreateField, CreatePermission, CreateResource, Fields, Manager, Permissions, Resources};
use integration_tests::{TestApp, assert_json_api_error, unique_email};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

/// Register a resource with a real provisioned data table, a single `title`
/// field, and one seeded row — mirrors `TestApp::register_owner_scoped_resource`
/// (`tests/src/lib.rs:516-581`), but kept local: that helper already covers
/// the filtered-owner case, and this setup (no filters, permissions granted
/// directly) is specific to these enforcement scenarios.
///
/// Returns the new resource's id.
async fn seed_resource_with_table(app: &TestApp, name: &str) -> Uuid {
    let db = app.db();

    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: name.to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");

    let manager = Manager::new(app.pool.clone());
    manager
        .ensure_table(name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(name)
        .await
        .expect("ensure_data_gin_index");

    Fields::new(Arc::clone(&db))
        .create(CreateField {
            resource_id: resource.id,
            name: "title".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        })
        .await
        .expect("create title field");

    let table = db::safe_table_name(name);
    let _row_id: Uuid = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO \"{table}\" (data) VALUES (jsonb_build_object('title', 'Sample')) \
         RETURNING id"
    )))
    .fetch_one(&app.pool)
    .await
    .expect("seed row");

    resource.id
}

/// Grant a permission by writing straight to `db::Permissions`, deliberately
/// bypassing the admin HTTP endpoint (and its `invalidate_all()` call) — the
/// point is to prove this is safe as long as it happens before any request
/// warms the resource cache.
async fn grant_permission(app: &TestApp, resource_id: Uuid, role: &str, action: &str) {
    Permissions::new(app.db())
        .create(CreatePermission {
            resource_id,
            role: role.to_owned(),
            action: action.to_owned(),
            fields: json!(["title"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("seed permission");
}

#[tokio::test]
async fn role_with_a_matching_read_permission_can_read() {
    let app = TestApp::spawn().await;
    let resource_id = seed_resource_with_table(&app, "widgets").await;
    grant_permission(&app, resource_id, "member", "read").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .get(app.url("/v1/widgets"))
        .send()
        .await
        .expect("get widgets");
    assert_eq!(
        response.status(),
        200,
        "a matching (role, action) permission must grant access"
    );
}

#[tokio::test]
async fn deleting_the_permission_makes_the_identical_request_403() {
    let app = TestApp::spawn().await;
    let resource_id = seed_resource_with_table(&app, "widgets").await;
    grant_permission(&app, resource_id, "member", "read").await;
    let admin = app.admin_client().await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    // Warms the resource cache with the permission in place.
    let warm = member
        .get(app.url("/v1/widgets"))
        .send()
        .await
        .expect("warm get");
    assert_eq!(warm.status(), 200, "read starts allowed");

    let list = admin
        .get(app.url(&format!(
            "/v1/metadata/permissions?resource_id={resource_id}&role=member"
        )))
        .send()
        .await
        .expect("list member permissions");
    assert_eq!(list.status(), 200);
    let body: Value = list.json().await.expect("permissions list json");
    let permission_id = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["attributes"]["action"] == json!("read"))
        .and_then(|row| row["id"].as_str())
        .expect("member has a read permission on widgets");

    // Through the admin HTTP endpoint, not `db::Permissions` directly — this
    // is the path that calls `invalidate_all()` and actually clears the
    // warm cache entry from the request above.
    let delete = admin
        .delete(app.url(&format!("/v1/metadata/permissions/{permission_id}")))
        .send()
        .await
        .expect("delete permission");
    assert_eq!(delete.status(), 204);

    // A stale cache entry would still return 200 here.
    let after = member
        .get(app.url("/v1/widgets"))
        .send()
        .await
        .expect("after get");
    let error_body = assert_json_api_error(after, 403).await;
    let detail = error_body["errors"][0]["detail"]
        .as_str()
        .expect("error detail is a string");
    assert!(
        detail.contains("member") && detail.contains("read"),
        "error detail should name the role and action: {detail:?}"
    );
}

#[tokio::test]
async fn a_resource_with_no_permissions_refuses_every_role() {
    let app = TestApp::spawn().await;
    seed_resource_with_table(&app, "widgets").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;
    let (guest, _guest_id) = app
        .signup_with_role("Guest", &unique_email("guest"), PASSWORD, Some("guest"))
        .await;

    for client in [&member, &guest] {
        let response = client
            .get(app.url("/v1/widgets"))
            .send()
            .await
            .expect("get widgets");
        assert_json_api_error(response, 403).await;
    }
}

#[tokio::test]
async fn a_permission_for_a_different_action_does_not_grant_read() {
    let app = TestApp::spawn().await;
    let resource_id = seed_resource_with_table(&app, "widgets").await;
    // Only `create`, never `read`.
    grant_permission(&app, resource_id, "member", "create").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .get(app.url("/v1/widgets"))
        .send()
        .await
        .expect("get widgets");
    let error_body = assert_json_api_error(response, 403).await;
    let detail = error_body["errors"][0]["detail"]
        .as_str()
        .expect("error detail is a string");
    assert!(
        detail.contains("member") && detail.contains("read"),
        "error detail should name the missing role/action combination: {detail:?}"
    );
}
