//! Proves `read_only` is enforced on the HTTP data plane: write verbs 403
//! even when matching create/update/delete permissions exist, while GET still
//! works for a role that has `read`.
//!
//! Permissions are seeded directly via `kernel::db::Permissions` before any request
//! touches the resource, so nothing is cached yet — same setup as
//! `permissions_enforcement.rs`.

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

use integration_tests::{TestApp, assert_json_api_error, step, unique_email};
use kernel::db::{
    AttachField, CreateField, CreatePermission, CreateResource, Fields, Permissions,
    ResourceFields, Resources,
};
use serde_json::json;
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";
const RESOURCE: &str = "readonly_archive";

/// Register a `read_only` resource with a provisioned data table, a `title`
/// field, write+read permissions for `member`, and one seeded row.
///
/// Returns the seeded row's id so PATCH/DELETE/GET-by-id have a target.
async fn seed_read_only_resource(app: &TestApp) -> Uuid {
    let db = app.db();

    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: RESOURCE.to_owned(),
            enabled: Some(true),
            read_only: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");

    let manager = kernel::db::schema_manager(&app.pool);
    manager
        .ensure_table(RESOURCE)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(RESOURCE)
        .await
        .expect("ensure_data_gin_index");

    let title = Fields::new(Arc::clone(&db))
        .create(CreateField {
            name: "title".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        })
        .await
        .expect("create title field");
    ResourceFields::new(Arc::clone(&db))
        .attach(AttachField {
            resource_id: resource.id,
            field_id: title.id,
            ..Default::default()
        })
        .await
        .expect("attach title field");

    let permissions = Permissions::new(app.db());
    for action in ["read", "create", "update", "delete"] {
        permissions
            .create(CreatePermission {
                resource_id: resource.id,
                role: "member".to_owned(),
                action: action.to_owned(),
                fields: json!(["title"]),
                filters: None,
                checks: None,
            })
            .await
            .expect("seed permission");
    }

    let table = kernel::db::safe_table_name(RESOURCE);
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO \"{table}\" (data) VALUES (jsonb_build_object('title', 'Sample')) \
         RETURNING id"
    )))
    .fetch_one(app.pg())
    .await
    .expect("seed row")
}

fn write_body() -> serde_json::Value {
    json!({
        "data": {
            "type": RESOURCE,
            "attributes": { "title": "should not land" }
        }
    })
}

async fn assert_read_only_forbidden(response: reqwest::Response) {
    let body = assert_json_api_error(response, 403).await;
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("error detail is a string");
    assert!(
        detail.contains("read-only"),
        "error detail should say the resource is read-only: {detail:?}"
    );
}

#[tokio::test]
async fn read_only_rejects_writes_even_when_permissions_exist() {
    let app = TestApp::spawn().await;
    let row_id = seed_read_only_resource(&app).await;

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    step("post_is_forbidden");
    let response = member
        .post(app.url(&format!("/v1/{RESOURCE}")))
        .json(&write_body())
        .send()
        .await
        .expect("post");
    assert_read_only_forbidden(response).await;

    step("patch_is_forbidden");
    let response = member
        .patch(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .json(&write_body())
        .send()
        .await
        .expect("patch");
    assert_read_only_forbidden(response).await;

    step("put_is_forbidden");
    let response = member
        .put(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .json(&write_body())
        .send()
        .await
        .expect("put");
    assert_read_only_forbidden(response).await;

    step("delete_is_forbidden");
    let response = member
        .delete(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .send()
        .await
        .expect("delete");
    assert_read_only_forbidden(response).await;

    step("get_collection_still_works");
    let response = member
        .get(app.url(&format!("/v1/{RESOURCE}")))
        .send()
        .await
        .expect("get collection");
    assert_eq!(
        response.status(),
        200,
        "a matching read permission must still grant GET"
    );

    step("get_item_still_works");
    let response = member
        .get(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .send()
        .await
        .expect("get item");
    assert_eq!(
        response.status(),
        200,
        "a matching read permission must still grant GET by id"
    );
}
