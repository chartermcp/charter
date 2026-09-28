//! Two live sessions, same role, owner-scoped resource: peer access is 404,
//! missing grants stay 403, and writes that would leave scope are 422.
//!
//! Complements `row_filter_parity` (single caller + seeded foreign UUID) with
//! real user A / user B cookies and create-time `checks` forge overwrite.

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
    ResourceFields, Resources, schema_manager,
};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";
const ROLE: &str = "member";
const RESOURCE: &str = "owned_notes";

fn owner_filter() -> Value {
    json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])
}

fn owner_check() -> Value {
    json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])
}

/// Resource with `owner_id` + `note`; member create stamps `owner_id` via checks;
/// read/update/delete (and create) carry the claim filter. Checks stay off update
/// so a forged ownership change is a `scope_violation`, not a silent re-stamp.
async fn register_owner_isolated_resource(app: &TestApp) -> Uuid {
    let db = app.db();
    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: RESOURCE.to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");

    schema_manager(&app.pool)
        .ensure_table(RESOURCE)
        .await
        .expect("create data table");

    let fields = Fields::new(Arc::clone(&db));
    let resource_fields = ResourceFields::new(Arc::clone(&db));
    for (name, field_type) in [("owner_id", "string"), ("note", "string")] {
        let field = fields
            .create(CreateField {
                name: name.to_owned(),
                field_type: field_type.to_owned(),
                ..Default::default()
            })
            .await
            .expect("create field");
        resource_fields
            .attach(AttachField {
                resource_id: resource.id,
                field_id: field.id,
                ..Default::default()
            })
            .await
            .expect("attach field");
    }

    let permissions = Permissions::new(Arc::clone(&db));
    let granted = json!(["owner_id", "note"]);
    let filter = Some(owner_filter());

    permissions
        .create(CreatePermission {
            resource_id: resource.id,
            role: ROLE.to_owned(),
            action: "create".to_owned(),
            fields: granted.clone(),
            filters: filter.clone(),
            checks: Some(owner_check()),
        })
        .await
        .expect("create permission");

    for action in ["read", "update", "delete"] {
        permissions
            .create(CreatePermission {
                resource_id: resource.id,
                role: ROLE.to_owned(),
                action: action.to_owned(),
                fields: granted.clone(),
                filters: filter.clone(),
                checks: None,
            })
            .await
            .expect("grant permission");
    }

    resource.id
}

async fn create_owned_note(
    app: &TestApp,
    client: &reqwest::Client,
    forged_owner: Uuid,
    note: &str,
) -> Uuid {
    let response = client
        .post(app.url(&format!("/v1/{RESOURCE}")))
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": {
                    "owner_id": forged_owner.to_string(),
                    "note": note,
                }
            }
        }))
        .send()
        .await
        .expect("create owned note");
    assert_eq!(
        response.status(),
        201,
        "create should succeed with checks overwrite: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("create json");
    Uuid::parse_str(body["data"]["id"].as_str().expect("id")).expect("parse created id")
}

#[tokio::test]
async fn two_members_cannot_see_or_mutate_each_others_rows() {
    step("two_members_cannot_see_or_mutate_each_others_rows");
    let app = TestApp::spawn().await;
    register_owner_isolated_resource(&app).await;

    let (client_a, id_a) = app
        .signup_with_role("Member A", &unique_email("member-a"), PASSWORD, Some(ROLE))
        .await;
    let (client_b, id_b) = app
        .signup_with_role("Member B", &unique_email("member-b"), PASSWORD, Some(ROLE))
        .await;

    // Forged body owner is B; create checks must stamp A's id instead.
    let row_id = create_owned_note(&app, &client_a, id_b, "a private note").await;

    let created: Value = client_a
        .get(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .send()
        .await
        .expect("a show")
        .json()
        .await
        .expect("a show json");
    assert_eq!(
        created["data"]["attributes"]["owner_id"],
        json!(id_a.to_string()),
        "checks must overwrite a forged owner_id"
    );

    let list_b: Value = client_b
        .get(app.url(&format!("/v1/{RESOURCE}")))
        .send()
        .await
        .expect("b list")
        .json()
        .await
        .expect("b list json");
    let row_id_str = row_id.to_string();
    assert!(
        !list_b["data"]
            .as_array()
            .expect("data array")
            .iter()
            .filter_map(|row| row["id"].as_str())
            .any(|id| id == row_id_str),
        "B's list must omit A's row: {list_b}"
    );

    for (verb, label) in [
        ("GET", "show"),
        ("PUT", "replace"),
        ("PATCH", "patch"),
        ("DELETE", "delete"),
    ] {
        let url = app.url(&format!("/v1/{RESOURCE}/{row_id}"));
        let request = match verb {
            "GET" => client_b.get(&url),
            "PUT" => client_b.put(&url).json(&json!({
                "data": {
                    "type": RESOURCE,
                    "attributes": {
                        "owner_id": id_b.to_string(),
                        "note": "hijacked",
                    }
                }
            })),
            "PATCH" => client_b.patch(&url).json(&json!({
                "data": {
                    "type": RESOURCE,
                    "attributes": { "note": "hijacked" }
                }
            })),
            "DELETE" => client_b.delete(&url),
            other => panic!("unexpected verb {other}"),
        };
        let response = request.send().await.unwrap_or_else(|_| panic!("b {label}"));
        assert_json_api_error(response, 404).await;
    }

    let still_a = client_a
        .get(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .send()
        .await
        .expect("a re-show");
    assert_eq!(still_a.status(), 200, "A must still read their row");

    let patch_a = client_a
        .patch(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": { "note": "still mine" }
            }
        }))
        .send()
        .await
        .expect("a patch");
    assert_eq!(patch_a.status(), 200, "A must still patch their row");
    let patched: Value = patch_a.json().await.expect("a patch json");
    assert_eq!(patched["data"]["attributes"]["note"], json!("still mine"));
}

#[tokio::test]
async fn owner_cannot_put_or_patch_ownership_out_of_scope() {
    step("owner_cannot_put_or_patch_ownership_out_of_scope");
    let app = TestApp::spawn().await;
    register_owner_isolated_resource(&app).await;

    let (client_a, id_a) = app
        .signup_with_role("Member A", &unique_email("member-a"), PASSWORD, Some(ROLE))
        .await;
    let (_client_b, id_b) = app
        .signup_with_role("Member B", &unique_email("member-b"), PASSWORD, Some(ROLE))
        .await;

    let row_id = create_owned_note(&app, &client_a, id_a, "before").await;

    let patch = client_a
        .patch(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": {
                    "owner_id": id_b.to_string(),
                    "note": "after patch",
                }
            }
        }))
        .send()
        .await
        .expect("a patch out of scope");
    let patch_body = assert_json_api_error(patch, 422).await;
    assert_eq!(
        patch_body["errors"][0]["code"],
        json!("scope_violation"),
        "{patch_body}"
    );

    let put = client_a
        .put(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": {
                    "owner_id": id_b.to_string(),
                    "note": "after put",
                }
            }
        }))
        .send()
        .await
        .expect("a put out of scope");
    let put_body = assert_json_api_error(put, 422).await;
    assert_eq!(
        put_body["errors"][0]["code"],
        json!("scope_violation"),
        "{put_body}"
    );

    let after: Value = client_a
        .get(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .send()
        .await
        .expect("a show")
        .json()
        .await
        .expect("a show json");
    assert_eq!(
        after["data"]["attributes"]["owner_id"],
        json!(id_a.to_string()),
        "owner must be untouched"
    );
    assert_eq!(
        after["data"]["attributes"]["note"],
        json!("before"),
        "refused writes must not persist"
    );
}

#[tokio::test]
async fn admin_since_does_not_bypass_owner_row_filters() {
    step("admin_since_does_not_bypass_owner_row_filters");
    let app = TestApp::spawn().await;
    register_owner_isolated_resource(&app).await;

    let (client_a, id_a) = app
        .signup_with_role("Member A", &unique_email("member-a"), PASSWORD, Some(ROLE))
        .await;
    let (client_b, id_b) = app
        .signup_with_role("Member B", &unique_email("member-b"), PASSWORD, Some(ROLE))
        .await;

    let row_id = create_owned_note(&app, &client_a, id_a, "admin cannot peek").await;

    // Control-plane admin flag must not widen the data-plane role's row scope.
    app.set_admin(id_b, true).await;

    let response = client_b
        .get(app.url(&format!("/v1/{RESOURCE}/{row_id}")))
        .send()
        .await
        .expect("admin-flagged member show peer row");
    assert_json_api_error(response, 404).await;

    let list: Value = client_b
        .get(app.url(&format!("/v1/{RESOURCE}")))
        .send()
        .await
        .expect("admin-flagged member list")
        .json()
        .await
        .expect("list json");
    let row_id_str = row_id.to_string();
    assert!(
        !list["data"]
            .as_array()
            .expect("data")
            .iter()
            .filter_map(|row| row["id"].as_str())
            .any(|id| id == row_id_str),
        "admin_since must not list peer rows: {list}"
    );
}
