//! Full CRUD coverage for the admin-only registry endpoints
//! (`/v1/metadata/{resources,fields,permissions,webhooks}`).
//!
//! `metadata_auth.rs` already pins down the admin gate; this suite assumes an
//! authenticated admin and exercises the create/read/update/delete lifecycle
//! plus the validation contract for each sub-resource. Note the wire shape that
//! differs from the data-plane `/v1/{resource}` endpoints:
//!   - requests are **flat** (`{"name": "widgets"}`), not JSON:API-enveloped;
//!   - responses **are** enveloped (`{"data": {"type", "id", "attributes"}}`);
//!   - unknown request keys are silently dropped (serde default) — metadata does
//!     NOT reject extras the way the data plane rejects `unknown_field`.
//!
//! There is no `/v1/metadata/roles` endpoint — a role is a string column on
//! `permissions`/`users`, so role management is exercised through `permissions`.
//!
//! Every test is arrange / act / assert.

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

use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

/// A registry-identifier-safe unique name: starts with a letter, then only
/// `[a-z0-9_]`, so it passes the `identifier` validation rule.
fn unique_name(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

/// Spawn an app, import the homes registry (so the schema + some rows exist),
/// and return the app alongside an authenticated **admin** client.
async fn setup() -> (TestApp, reqwest::Client) {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;
    let (admin, _id) = app
        .signup_with_role(
            "Registry Admin",
            &format!("admin-{}@example.test", Uuid::new_v4()),
            PASSWORD,
            Some("admin"),
        )
        .await;
    (app, admin)
}

/// Create a metadata `resources` row and return its id — the parent that
/// `fields` and `permissions` rows hang off of.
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

/// Status code + parsed body, the two things every assertion below wants.
async fn status_and_body(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body: Value = response.json().await.expect("json body");
    (status, body)
}

// ===========================================================================
// resources
// ===========================================================================

#[tokio::test]
async fn resources_full_crud_lifecycle() {
    // Arrange.
    let (app, admin) = setup().await;
    let name = unique_name("widgets");

    // Act + Assert: CREATE.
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

    // Act + Assert: LIST contains the new row.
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

    // Act + Assert: GET by id.
    let show = admin
        .get(app.url(&format!("/v1/metadata/resources/{id}")))
        .send()
        .await
        .expect("get");
    assert_eq!(show.status(), 200);
    let shown: Value = show.json().await.expect("show json");
    assert_eq!(shown["data"]["attributes"]["name"], json!(name));

    // Act + Assert: PATCH updates the description.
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

    // Act + Assert: DELETE, then it's gone, and a second delete 404s.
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

#[tokio::test]
async fn resources_missing_name_is_422_missing_field() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: `name` is the only hard-required key; omit it entirely.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({}))
        .send()
        .await
        .expect("create empty");

    // Assert: serde-level missing field → 422 with a root-relative pointer.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("missing_field"));
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/name")
    );
}

#[tokio::test]
async fn resources_blank_name_is_422_required() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: present but blank — clears serde, fails the `required` rule.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": "   " }))
        .send()
        .await
        .expect("create blank");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("required"));
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/name")
    );
}

#[tokio::test]
async fn resources_non_identifier_name_is_422() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: hyphen isn't a legal Postgres identifier character.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": "not-an-identifier" }))
        .send()
        .await
        .expect("create bad ident");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("invalid_identifier")
    );
}

#[tokio::test]
async fn resources_duplicate_name_is_409_conflict() {
    // Arrange: a resource that already exists.
    let (app, admin) = setup().await;
    let name = unique_name("dupe");
    let _ = create_resource(&app, &admin, &name).await;

    // Act: create the same name again.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": name }))
        .send()
        .await
        .expect("create dup");

    // Assert: unique violation surfaces as a 409 conflict.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 409);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("conflict"));
}

#[tokio::test]
async fn resources_empty_body_is_400_invalid_json() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: JSON content-type but a zero-length body.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .header(CONTENT_TYPE, "application/json")
        .body("")
        .send()
        .await
        .expect("create empty body");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 400);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("invalid_json"));
}

#[tokio::test]
async fn resources_wrong_content_type_is_415() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: a perfectly valid JSON body, but mislabeled content type.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .header(CONTENT_TYPE, "text/plain")
        .body(r#"{"name":"widgets"}"#)
        .send()
        .await
        .expect("create wrong ctype");

    // Assert.
    assert_eq!(response.status(), 415);
}

#[tokio::test]
async fn resources_extra_keys_are_dropped_not_rejected() {
    // Arrange.
    let (app, admin) = setup().await;
    let name = unique_name("extra");

    // Act: send an undeclared key alongside the valid ones.
    let response = admin
        .post(app.url("/v1/metadata/resources"))
        .json(&json!({ "name": name, "totally_made_up": "ignored" }))
        .send()
        .await
        .expect("create extra key");

    // Assert: metadata silently drops unknowns — create succeeds and the bogus
    // key never appears in the persisted attributes.
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.expect("create json");
    assert!(
        body["data"]["attributes"]
            .as_object()
            .is_some_and(|a| !a.contains_key("totally_made_up")),
        "unknown key must be dropped, not echoed: {body}"
    );
}

// ===========================================================================
// fields
// ===========================================================================

#[tokio::test]
async fn fields_full_crud_lifecycle() {
    // Arrange: a parent resource.
    let (app, admin) = setup().await;
    let resource_id = create_resource(&app, &admin, &unique_name("catalog")).await;
    let field_name = unique_name("headline");

    // Act + Assert: CREATE a string field.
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
    assert_eq!(
        created["data"]["relationships"]["resource"]["data"]["id"].as_str(),
        Some(resource_id.to_string().as_str())
    );
    let id = created["data"]["id"].as_str().expect("id").to_owned();

    // Act + Assert: LIST scoped to the parent resource includes it.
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
        "scoped list should contain the field: {listed}"
    );

    // Act + Assert: GET.
    let show = admin
        .get(app.url(&format!("/v1/metadata/fields/{id}")))
        .send()
        .await
        .expect("get field");
    assert_eq!(show.status(), 200);

    // Act + Assert: PATCH flips `required`.
    let patch = admin
        .patch(app.url(&format!("/v1/metadata/fields/{id}")))
        .json(&json!({ "required": true }))
        .send()
        .await
        .expect("patch field");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(patched["data"]["attributes"]["required"], json!(true));

    // Act + Assert: DELETE then 404.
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

#[tokio::test]
async fn fields_missing_required_is_422_missing_field() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act.
    let response = admin
        .post(app.url("/v1/metadata/fields"))
        .json(&json!({}))
        .send()
        .await
        .expect("create empty field");

    // Assert: resource_id/name/type are all serde-required; the first missing
    // one surfaces as `missing_field`.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("missing_field"));
}

#[tokio::test]
async fn fields_invalid_type_is_422() {
    // Arrange.
    let (app, admin) = setup().await;
    let resource_id = create_resource(&app, &admin, &unique_name("catalog")).await;

    // Act.
    let response = admin
        .post(app.url("/v1/metadata/fields"))
        .json(&json!({
            "resource_id": resource_id,
            "name": unique_name("f"),
            "type": "spaceship",
        }))
        .send()
        .await
        .expect("create bad type");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("invalid_value"));
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/type")
    );
}

#[tokio::test]
async fn fields_enum_without_values_is_422() {
    // Arrange.
    let (app, admin) = setup().await;
    let resource_id = create_resource(&app, &admin, &unique_name("catalog")).await;

    // Act: declaring an enum field without any `enum_values`.
    let response = admin
        .post(app.url("/v1/metadata/fields"))
        .json(&json!({
            "resource_id": resource_id,
            "name": unique_name("kind"),
            "type": "enum",
        }))
        .send()
        .await
        .expect("create enum no values");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert!(
        body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["source"]["pointer"]
                .as_str()
                .is_some_and(|p| p.ends_with("/enum_values"))),
        "enum field must flag enum_values: {body}"
    );
}

#[tokio::test]
async fn fields_unknown_resource_id_is_400_foreign_key() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: a syntactically valid but nonexistent parent.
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

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 400);
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("foreign_key_violation")
    );
}

// ===========================================================================
// permissions
// ===========================================================================

#[tokio::test]
async fn permissions_full_crud_lifecycle() {
    // Arrange: a parent resource.
    let (app, admin) = setup().await;
    let resource_id = create_resource(&app, &admin, &unique_name("docs")).await;

    // Act + Assert: CREATE a read permission for a fresh role.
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

    // Act + Assert: GET.
    let show = admin
        .get(app.url(&format!("/v1/metadata/permissions/{id}")))
        .send()
        .await
        .expect("get permission");
    assert_eq!(show.status(), 200);

    // Act + Assert: PATCH the action.
    let patch = admin
        .patch(app.url(&format!("/v1/metadata/permissions/{id}")))
        .json(&json!({ "action": "update" }))
        .send()
        .await
        .expect("patch permission");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(patched["data"]["attributes"]["action"], json!("update"));

    // Act + Assert: DELETE then 404.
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

#[tokio::test]
async fn permissions_invalid_action_is_422() {
    // Arrange.
    let (app, admin) = setup().await;
    let resource_id = create_resource(&app, &admin, &unique_name("docs")).await;

    // Act.
    let response = admin
        .post(app.url("/v1/metadata/permissions"))
        .json(&json!({
            "resource_id": resource_id,
            "role": "viewer",
            "action": "frobnicate",
        }))
        .send()
        .await
        .expect("create bad action");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("invalid_value"));
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/action")
    );
}

#[tokio::test]
async fn permissions_import_action_is_rejected_by_metadata_endpoint() {
    // Arrange: `import` is a valid action in the YAML config importer, but the
    // metadata permissions endpoint intentionally accepts only
    // create/read/update/delete. This test documents (and guards) that divergence.
    let (app, admin) = setup().await;
    let resource_id = create_resource(&app, &admin, &unique_name("docs")).await;

    // Act.
    let response = admin
        .post(app.url("/v1/metadata/permissions"))
        .json(&json!({
            "resource_id": resource_id,
            "role": "agent",
            "action": "import",
        }))
        .send()
        .await
        .expect("create import action");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("invalid_value"));
}

#[tokio::test]
async fn permissions_missing_required_is_422() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act.
    let response = admin
        .post(app.url("/v1/metadata/permissions"))
        .json(&json!({}))
        .send()
        .await
        .expect("create empty permission");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("missing_field"));
}

#[tokio::test]
async fn permissions_unknown_resource_id_is_400_foreign_key() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act.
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

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 400);
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("foreign_key_violation")
    );
}

// ===========================================================================
// webhooks
// ===========================================================================

#[tokio::test]
async fn webhooks_full_crud_lifecycle() {
    // Arrange.
    let (app, admin) = setup().await;
    let name = unique_name("notifier");

    // Act + Assert: CREATE.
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

    // Act + Assert: LIST contains it.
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

    // Act + Assert: GET.
    let show = admin
        .get(app.url(&format!("/v1/metadata/webhooks/{id}")))
        .send()
        .await
        .expect("get webhook");
    assert_eq!(show.status(), 200);

    // Act + Assert: PATCH disables it.
    let patch = admin
        .patch(app.url(&format!("/v1/metadata/webhooks/{id}")))
        .json(&json!({ "enabled": false }))
        .send()
        .await
        .expect("patch webhook");
    assert_eq!(patch.status(), 200);
    let patched: Value = patch.json().await.expect("patch json");
    assert_eq!(patched["data"]["attributes"]["enabled"], json!(false));

    // Act + Assert: DELETE then 404.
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

#[tokio::test]
async fn webhooks_bad_url_is_422() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: a non-HTTP scheme.
    let response = admin
        .post(app.url("/v1/metadata/webhooks"))
        .json(&json!({
            "name": unique_name("bad"),
            "url": "ftp://nope.example.com",
            "event_pattern": "properties.*",
        }))
        .send()
        .await
        .expect("create bad url");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("invalid_url"));
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/url")
    );
}

#[tokio::test]
async fn webhooks_missing_required_is_422() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act.
    let response = admin
        .post(app.url("/v1/metadata/webhooks"))
        .json(&json!({}))
        .send()
        .await
        .expect("create empty webhook");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert_eq!(body["errors"][0]["code"].as_str(), Some("missing_field"));
}

#[tokio::test]
async fn webhooks_retry_config_out_of_range_is_422() {
    // Arrange.
    let (app, admin) = setup().await;

    // Act: max_attempts must be >= 1.
    let response = admin
        .post(app.url("/v1/metadata/webhooks"))
        .json(&json!({
            "name": unique_name("retry"),
            "url": "https://hooks.example.com/x",
            "event_pattern": "properties.*",
            "retry_config": {
                "max_attempts": 0,
                "backoff_multiplier": 2.0,
                "initial_delay_ms": 1000,
                "max_delay_ms": 60000,
            },
        }))
        .send()
        .await
        .expect("create bad retry");

    // Assert.
    let (status, body) = status_and_body(response).await;
    assert_eq!(status, 422);
    assert!(
        body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["code"].as_str() == Some("out_of_range")),
        "retry_config violation should be out_of_range: {body}"
    );
}

// ===========================================================================
// auth gate on every sub-resource
// ===========================================================================

/// All four metadata sub-resources, with one collection and one item path each.
const SUBRESOURCES: [&str; 4] = ["resources", "fields", "permissions", "webhooks"];

#[tokio::test]
async fn metadata_subresources_reject_anonymous() {
    // Arrange: no credentials at all.
    let app = TestApp::spawn().await;
    let anon = reqwest::Client::new();

    // Act + Assert: collection GET/POST and item DELETE all 401 before the
    // handler can run.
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

#[tokio::test]
async fn metadata_subresources_reject_non_admin() {
    // Arrange: an authenticated but non-admin (default `user`) client.
    let app = TestApp::spawn().await;
    let (user, _id) = app
        .signup_with_role(
            "Plain User",
            &format!("user-{}@example.test", Uuid::new_v4()),
            PASSWORD,
            None,
        )
        .await;

    // Act + Assert: the admin gate returns 403 for every sub-resource.
    for sub in SUBRESOURCES {
        let collection = app.url(&format!("/v1/metadata/{sub}"));
        let item = app.url(&format!("/v1/metadata/{sub}/{}", Uuid::new_v4()));

        let get = user.get(&collection).send().await.expect("user get");
        assert_eq!(get.status(), 403, "non-admin GET {sub}");

        let post = user
            .post(&collection)
            .json(&json!({ "name": "x" }))
            .send()
            .await
            .expect("user post");
        assert_eq!(post.status(), 403, "non-admin POST {sub}");

        let delete = user.delete(&item).send().await.expect("user delete");
        assert_eq!(delete.status(), 403, "non-admin DELETE {sub}");
    }
}
