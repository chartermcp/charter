//! Full CRUD coverage for the admin-only registry endpoints
//! (`/v1/metadata/{resources,fields,permissions,webhooks}`). Requests are flat JSON, not
//! JSON:API-enveloped, and unknown keys are silently dropped rather than rejected.
//!
//! List assertions use `.any(|r| r.id == id)` rather than exact counts, since steps
//! share one Postgres container and state carries across them.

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
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

/// A unique name passing the `identifier` validation rule (`[a-z0-9_]`, starts with a letter).
fn unique_name(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

async fn setup_admin(app: &TestApp) -> reqwest::Client {
    app.admin_client().await
}

/// Fields and permissions in the tests below are created against this resource's id.
async fn create_resource(app: &TestApp, admin: &reqwest::Client, name: &str) -> Uuid {
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": name }))
        .send()
        .await
        .expect("create resource");
    assert_eq!(
        response.status(),
        201,
        "resource create should be 201: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("create json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("resource id in response")
}

/// Avoids re-parsing the response body twice in each assertion below.
async fn status_and_body(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body: Value = response.json().await.expect("json body");
    (status, body)
}

// Each step creates and deletes its own row, so the four are order-independent.
#[tokio::test]
async fn metadata_full_crud_lifecycles() {
    let app = TestApp::spawn_with_homes_registry().await;
    let admin = setup_admin(&app).await;

    step_resources_full_crud_lifecycle(&app, &admin).await;
    step_resources_duplicate_name_is_409_conflict(&app, &admin).await;
    step_fields_full_crud_lifecycle(&app, &admin).await;
    step_fields_unknown_resource_id_is_400_foreign_key(&app, &admin).await;
    step_permissions_full_crud_lifecycle(&app, &admin).await;
    step_permissions_unknown_resource_id_is_400_foreign_key(&app, &admin).await;
    step_webhooks_full_crud_lifecycle(&app, &admin).await;
}

/// Checked uniformly across all four sub-resources so a gap doesn't slip
/// through unnoticed. Uses the plain app since neither step needs the
/// registry imported.
#[tokio::test]
async fn metadata_admin_gate() {
    let app = TestApp::spawn().await;

    step_metadata_subresources_reject_anonymous(&app).await;
    step_metadata_subresources_reject_non_admin(&app).await;
}

async fn step_resources_full_crud_lifecycle(app: &TestApp, admin: &reqwest::Client) {
    step("resources_full_crud_lifecycle");
    let name = unique_name("widgets");

    let create = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": name, "description": "Widget catalog" }))
        .send()
        .await
        .expect("create");
    assert_eq!(create.status(), 201);
    let created: Value = create.json().await.expect("create json");
    assert_eq!(created["data"]["type"], json!("resources"));
    assert_eq!(created["data"]["attributes"]["name"], json!(name));
    let id = created["data"]["id"].as_str().expect("id").to_owned();

    let list = admin
        .get(app.url("/v1/metadata/resources"))
        .send()
        .await
        .expect("list");
    assert_eq!(list.status(), 200);
    let listed: Value = list.json().await.expect("list json");
    assert!(
        listed["data"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["id"].as_str() == Some(id.as_str())),
        "list should contain the created resource: {listed}"
    );

    let show = admin
        .get(app.url(&format!("/v1/metadata/resources/{id}")))
        .send()
        .await
        .expect("get");
    assert_eq!(show.status(), 200);
    let shown: Value = show.json().await.expect("show json");
    assert_eq!(shown["data"]["attributes"]["name"], json!(name));

    let patch = admin
        .patch(app.url(&format!("/v1/metadata/resources/{id}")))
        .json(&json!({ "description": "Updated catalog" }))
        .send()
        .await
        .expect("patch");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(
        patched["data"]["attributes"]["description"],
        json!("Updated catalog")
    );

    let delete = admin
        .delete(app.url(&format!("/v1/metadata/resources/{id}")))
        .send()
        .await
        .expect("delete");
    assert_eq!(delete.status(), 204);

    let gone = admin
        .get(app.url(&format!("/v1/metadata/resources/{id}")))
        .send()
        .await
        .expect("get deleted");
    assert_eq!(gone.status(), 404);
    let (_, gone_body) = status_and_body(gone).await;
    assert_eq!(gone_body["errors"][0]["code"].as_str(), Some("not_found"));

    let delete_again = admin
        .delete(app.url(&format!("/v1/metadata/resources/{id}")))
        .send()
        .await
        .expect("delete again");
    assert_eq!(delete_again.status(), 404);
}

async fn step_resources_duplicate_name_is_409_conflict(app: &TestApp, admin: &reqwest::Client) {
    step("resources_duplicate_name_is_409_conflict");
    let name = unique_name("dupe");
    let _ = create_resource(app, admin, &name).await;

    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": name }))
        .send()
        .await
        .expect("create dup");

    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 409);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("conflict"));
}

async fn step_fields_full_crud_lifecycle(app: &TestApp, admin: &reqwest::Client) {
    step("fields_full_crud_lifecycle");
    let resource_id = create_resource(app, admin, &unique_name("catalog")).await;
    let field_name = unique_name("headline");

    let create = admin
        .post(app.url("/v1/metadata/fields"))
        .json(&json!({
            "resource_id": resource_id,
            "name": field_name,
            "type": "string",
        }))
        .send()
        .await
        .expect("create field");
    assert_eq!(
        create.status(),
        201,
        "field create should be 201: {:?}",
        create.text().await.ok()
    );
    let created: Value = create.json().await.expect("create json");
    assert_eq!(created["data"]["type"], json!("fields"));
    assert_eq!(created["data"]["attributes"]["name"], json!(field_name));
    assert_eq!(created["data"]["attributes"]["type"], json!("string"));
    // Fields still expose a JSON:API relationship back to their parent resource.
    assert_eq!(
        created["data"]["relationships"]["resource"]["data"]["id"].as_str(),
        Some(resource_id.to_string().as_str())
    );
    let id = created["data"]["id"].as_str().expect("id").to_owned();

    let list = admin
        .get(app.url(&format!("/v1/metadata/fields?resource_id={resource_id}")))
        .send()
        .await
        .expect("list fields");
    assert_eq!(list.status(), 200);
    let listed: Value = list.json().await.expect("list json");
    assert!(
        listed["data"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["id"].as_str() == Some(id.as_str())),
        // `resource_id` scoping must not accidentally hide the row it owns.
        "scoped list should contain the field: {listed}"
    );

    let show = admin
        .get(app.url(&format!("/v1/metadata/fields/{id}")))
        .send()
        .await
        .expect("get field");
    assert_eq!(show.status(), 200);

    let patch = admin
        .patch(app.url(&format!("/v1/metadata/fields/{id}")))
        .json(&json!({ "required": true }))
        .send()
        .await
        .expect("patch field");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(patched["data"]["attributes"]["required"], json!(true));

    let delete = admin
        .delete(app.url(&format!("/v1/metadata/fields/{id}")))
        .send()
        .await
        .expect("delete field");
    assert_eq!(delete.status(), 204);
    let gone = admin
        .get(app.url(&format!("/v1/metadata/fields/{id}")))
        .send()
        .await
        .expect("get deleted field");
    assert_eq!(gone.status(), 404);
}

async fn step_fields_unknown_resource_id_is_400_foreign_key(
    app: &TestApp,
    admin: &reqwest::Client,
) {
    step("fields_unknown_resource_id_is_400_foreign_key");
    let response = admin
        .post(app.url("/v1/metadata/fields"))
        .json(&json!({
            "resource_id": Uuid::new_v4(),
            "name": unique_name("orphan"),
            "type": "string",
        }))
        .send()
        .await
        .expect("create orphan field");

    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 400);
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("foreign_key_violation")
    );
}

async fn step_permissions_full_crud_lifecycle(app: &TestApp, admin: &reqwest::Client) {
    step("permissions_full_crud_lifecycle");
    let resource_id = create_resource(app, admin, &unique_name("docs")).await;

    let create = admin
        .post(app.url("/v1/metadata/permissions"))
        .json(&json!({
            "resource_id": resource_id,
            "role": "viewer",
            "action": "read",
            "fields": ["title"],
        }))
        .send()
        .await
        .expect("create permission");
    assert_eq!(
        create.status(),
        201,
        "permission create should be 201: {:?}",
        create.text().await.ok()
    );
    let created: Value = create.json().await.expect("create json");
    assert_eq!(created["data"]["type"], json!("permissions"));
    assert_eq!(created["data"]["attributes"]["role"], json!("viewer"));
    assert_eq!(created["data"]["attributes"]["action"], json!("read"));
    assert_eq!(created["data"]["attributes"]["fields"], json!(["title"]));
    let id = created["data"]["id"].as_str().expect("id").to_owned();

    let show = admin
        .get(app.url(&format!("/v1/metadata/permissions/{id}")))
        .send()
        .await
        .expect("get permission");
    assert_eq!(show.status(), 200);

    let patch = admin
        .patch(app.url(&format!("/v1/metadata/permissions/{id}")))
        .json(&json!({ "action": "update" }))
        .send()
        .await
        .expect("patch permission");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(patched["data"]["attributes"]["action"], json!("update"));

    let delete = admin
        .delete(app.url(&format!("/v1/metadata/permissions/{id}")))
        .send()
        .await
        .expect("delete permission");
    assert_eq!(delete.status(), 204);
    let gone = admin
        .get(app.url(&format!("/v1/metadata/permissions/{id}")))
        .send()
        .await
        .expect("get deleted permission");
    assert_eq!(gone.status(), 404);
}

async fn step_permissions_unknown_resource_id_is_400_foreign_key(
    app: &TestApp,
    admin: &reqwest::Client,
) {
    step("permissions_unknown_resource_id_is_400_foreign_key");
    let response = admin
        .post(app.url("/v1/metadata/permissions"))
        .json(&json!({
            "resource_id": Uuid::new_v4(),
            "role": "viewer",
            "action": "read",
        }))
        .send()
        .await
        .expect("create orphan permission");

    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 400);
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("foreign_key_violation")
    );
}

async fn step_webhooks_full_crud_lifecycle(app: &TestApp, admin: &reqwest::Client) {
    step("webhooks_full_crud_lifecycle");
    let name = unique_name("notifier");

    let create = admin
        .post(app.url("/v1/metadata/webhooks"))
        .json(&json!({
            "name": name,
            "url": "https://hooks.example.com/endpoint",
            "event_pattern": "properties.*",
        }))
        .send()
        .await
        .expect("create webhook");
    assert_eq!(
        create.status(),
        201,
        "webhook create should be 201: {:?}",
        create.text().await.ok()
    );
    let created: Value = create.json().await.expect("create json");
    assert_eq!(created["data"]["type"], json!("webhooks"));
    assert_eq!(created["data"]["attributes"]["name"], json!(name));
    assert_eq!(
        created["data"]["attributes"]["url"],
        json!("https://hooks.example.com/endpoint")
    );
    assert_eq!(
        created["data"]["attributes"]["event_pattern"],
        json!("properties.*")
    );
    let id = created["data"]["id"].as_str().expect("id").to_owned();

    let list = admin
        .get(app.url("/v1/metadata/webhooks"))
        .send()
        .await
        .expect("list webhooks");
    assert_eq!(list.status(), 200);
    let listed: Value = list.json().await.expect("list json");
    assert!(
        listed["data"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["id"].as_str() == Some(id.as_str())),
        "list should contain the webhook: {listed}"
    );

    let show = admin
        .get(app.url(&format!("/v1/metadata/webhooks/{id}")))
        .send()
        .await
        .expect("get webhook");
    assert_eq!(show.status(), 200);

    let patch = admin
        .patch(app.url(&format!("/v1/metadata/webhooks/{id}")))
        .json(&json!({ "enabled": false }))
        .send()
        .await
        .expect("patch webhook");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(patched["data"]["attributes"]["enabled"], json!(false));

    let delete = admin
        .delete(app.url(&format!("/v1/metadata/webhooks/{id}")))
        .send()
        .await
        .expect("delete webhook");
    assert_eq!(delete.status(), 204);
    let gone = admin
        .get(app.url(&format!("/v1/metadata/webhooks/{id}")))
        .send()
        .await
        .expect("get deleted webhook");
    assert_eq!(gone.status(), 404);
}

/// All four metadata sub-resources, with one collection and one item path each.
const SUBRESOURCES: [&str; 4] = ["resources", "fields", "permissions", "webhooks"];

async fn step_metadata_subresources_reject_anonymous(app: &TestApp) {
    step("metadata_subresources_reject_anonymous");
    let anon = reqwest::Client::new();

    // Collection GET/POST and item DELETE all 401 before the handler runs.
    for sub in SUBRESOURCES {
        let collection = app.url(&format!("/v1/metadata/{sub}"));
        let item = app.url(&format!("/v1/metadata/{sub}/{}", Uuid::new_v4()));

        let get = anon.get(&collection).send().await.expect("anon get");
        assert_eq!(get.status(), 401, "anon GET {sub}");

        let post = anon
            .post(&collection)
            .json(&json!({ "name": "x" }))
            .send()
            .await
            .expect("anon post");
        assert_eq!(post.status(), 401, "anon POST {sub}");

        let delete = anon.delete(&item).send().await.expect("anon delete");
        assert_eq!(delete.status(), 401, "anon DELETE {sub}");
    }
}

async fn step_metadata_subresources_reject_non_admin(app: &TestApp) {
    step("metadata_subresources_reject_non_admin");
    let (user, _id) = app
        .signup_with_role("Plain User", &unique_email("plain"), PASSWORD, None)
        .await;

    for sub in SUBRESOURCES {
        let collection = app.url(&format!("/v1/metadata/{sub}"));
        let item = app.url(&format!("/v1/metadata/{sub}/{}", Uuid::new_v4()));

        // 401 rather than 403 throughout: control-plane access is `admin_since`
        // being set, so there is no authenticated-but-unauthorized state to
        // report — and a distinct status would leak who is an operator.
        let get = user.get(&collection).send().await.expect("user get");
        assert_eq!(get.status(), 401, "non-admin GET {sub}");

        let post = user
            .post(&collection)
            .json(&json!({ "name": "x" }))
            .send()
            .await
            .expect("user post");
        assert_eq!(post.status(), 401, "non-admin POST {sub}");

        let delete = user.delete(&item).send().await.expect("user delete");
        assert_eq!(delete.status(), 401, "non-admin DELETE {sub}");
    }
}
