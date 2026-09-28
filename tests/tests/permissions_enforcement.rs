//! Proves `crates/server/src/services/resource/filters.rs`'s `pick_permission`
//! — today only unit-tested in isolation — behaves the same way across a real
//! HTTP request cycle: a matching `(role, action)` permission grants access,
//! anything else 403s.
//!
//! Permissions here are always seeded directly via `kernel::db::Permissions` before
//! any request touches the resource, so nothing is cached yet — safe under
//! the 60s resource-metadata cache (`server::middleware::resource_cache`).
//! The case where a permission is mutated *between* two requests on the same
//! resource (and must go through the admin HTTP endpoint to invalidate the
//! warm cache entry) now lives in `metadata_cache.rs`'s
//! `metadata_cache_invalidation` chain, alongside its other
//! admin-mutation-invalidates-cache scenarios.
//!
//! All checks share one app/container; each registers its own
//! uniquely-named resource before any request touches it.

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

use integration_tests::{TestApp, assert_json_api_error, ensure_field, step, unique_email};
use kernel::db::{
    AttachField, CreateField, CreatePermission, CreateResource, Permissions, ResourceFields,
    Resources,
};
use serde_json::json;
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

/// Register a resource with a real provisioned data table, a single `title`
/// field, and one seeded row — mirrors `TestApp::register_owner_scoped_resource`
/// (`tests/src/lib.rs:516-581`), but kept local: that helper already covers
/// the filtered-owner case, and this setup (no filters, permissions granted
/// directly) is specific to these enforcement scenarios.
///
/// Returns the new resource's id and the seeded row id.
async fn seed_resource_with_table(app: &TestApp, name: &str) -> (Uuid, Uuid) {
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

    let manager = kernel::db::schema_manager(&app.pool);
    manager
        .ensure_table(name)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(name)
        .await
        .expect("ensure_data_gin_index");

    let title = ensure_field(
        &db,
        CreateField {
            name: "title".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        },
    )
    .await;
    ResourceFields::new(Arc::clone(&db))
        .attach(AttachField {
            resource_id: resource.id,
            field_id: title.id,
            ..Default::default()
        })
        .await
        .expect("attach title field");

    let table = kernel::db::safe_table_name(name);
    let row_id: Uuid = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO \"{table}\" (data) VALUES (jsonb_build_object('title', 'Sample')) \
         RETURNING id"
    )))
    .fetch_one(app.pg())
    .await
    .expect("seed row");

    (resource.id, row_id)
}

/// Grant a permission by writing straight to `kernel::db::Permissions`, deliberately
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

async fn step_role_with_a_matching_read_permission_can_read(app: &TestApp) {
    step("role_with_a_matching_read_permission_can_read");

    let (resource_id, _row_id) = seed_resource_with_table(app, "widgets_read_ok").await;
    grant_permission(app, resource_id, "member", "read").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .get(app.url("/v1/widgets_read_ok"))
        .send()
        .await
        .expect("get widgets");
    assert_eq!(
        response.status(),
        200,
        "a matching (role, action) permission must grant access"
    );
}

async fn step_a_resource_with_no_permissions_refuses_every_role(app: &TestApp) {
    step("a_resource_with_no_permissions_refuses_every_role");

    let (_resource_id, _row_id) = seed_resource_with_table(app, "widgets_no_perms").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;
    let (guest, _guest_id) = app
        .signup_with_role("Guest", &unique_email("guest"), PASSWORD, Some("guest"))
        .await;

    for client in [&member, &guest] {
        let response = client
            .get(app.url("/v1/widgets_no_perms"))
            .send()
            .await
            .expect("get widgets");
        assert_json_api_error(response, 403).await;
    }
}

async fn step_a_permission_for_a_different_action_does_not_grant_read(app: &TestApp) {
    step("a_permission_for_a_different_action_does_not_grant_read");

    let (resource_id, _row_id) = seed_resource_with_table(app, "widgets_wrong_action").await;
    // Only `create`, never `read`.
    grant_permission(app, resource_id, "member", "create").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .get(app.url("/v1/widgets_wrong_action"))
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

async fn step_missing_update_permission_forbids_patch(app: &TestApp) {
    step("missing_update_permission_forbids_patch");

    let (resource_id, row_id) = seed_resource_with_table(app, "widgets_no_update").await;
    grant_permission(app, resource_id, "member", "read").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .patch(app.url(&format!("/v1/widgets_no_update/{row_id}")))
        .json(&json!({
            "data": {
                "type": "widgets_no_update",
                "attributes": { "title": "nope" },
            }
        }))
        .send()
        .await
        .expect("patch without update grant");
    let body = assert_json_api_error(response, 403).await;
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("error detail is a string");
    assert!(
        detail.contains("member") && detail.contains("update"),
        "error detail should name the missing role/action combination: {detail:?}"
    );
}

async fn step_matching_update_permission_allows_patch(app: &TestApp) {
    step("matching_update_permission_allows_patch");

    let (resource_id, row_id) = seed_resource_with_table(app, "widgets_update_ok").await;
    grant_permission(app, resource_id, "member", "read").await;
    grant_permission(app, resource_id, "member", "update").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .patch(app.url(&format!("/v1/widgets_update_ok/{row_id}")))
        .json(&json!({
            "data": {
                "type": "widgets_update_ok",
                "attributes": { "title": "updated" },
            }
        }))
        .send()
        .await
        .expect("patch with update grant");
    assert_eq!(
        response.status(),
        200,
        "matching update grant must allow PATCH"
    );
}

async fn step_missing_delete_permission_forbids_delete(app: &TestApp) {
    step("missing_delete_permission_forbids_delete");

    let (resource_id, row_id) = seed_resource_with_table(app, "widgets_no_delete").await;
    grant_permission(app, resource_id, "member", "read").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .delete(app.url(&format!("/v1/widgets_no_delete/{row_id}")))
        .send()
        .await
        .expect("delete without delete grant");
    let body = assert_json_api_error(response, 403).await;
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("error detail is a string");
    assert!(
        detail.contains("member") && detail.contains("delete"),
        "error detail should name the missing role/action combination: {detail:?}"
    );
}

async fn step_matching_delete_permission_allows_delete(app: &TestApp) {
    step("matching_delete_permission_allows_delete");

    let (resource_id, row_id) = seed_resource_with_table(app, "widgets_delete_ok").await;
    grant_permission(app, resource_id, "member", "read").await;
    grant_permission(app, resource_id, "member", "delete").await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    let response = member
        .delete(app.url(&format!("/v1/widgets_delete_ok/{row_id}")))
        .send()
        .await
        .expect("delete with delete grant");
    assert_eq!(
        response.status(),
        204,
        "matching delete grant must allow DELETE"
    );
}

#[tokio::test]
async fn permission_matrix() {
    let app = TestApp::spawn().await;

    step_role_with_a_matching_read_permission_can_read(&app).await;
    step_a_resource_with_no_permissions_refuses_every_role(&app).await;
    step_a_permission_for_a_different_action_does_not_grant_read(&app).await;
    step_missing_update_permission_forbids_patch(&app).await;
    step_matching_update_permission_allows_patch(&app).await;
    step_missing_delete_permission_forbids_delete(&app).await;
    step_matching_delete_permission_allows_delete(&app).await;
}
