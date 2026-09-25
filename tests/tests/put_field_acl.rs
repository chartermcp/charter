//! PUT with a field-restricted `update` permission must not wipe keys the
//! caller cannot write. Writable keys omitted from the body are still
//! cleared (replace semantics); PATCH continues to preserve omitted
//! writable keys.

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
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";
const RESOURCE: &str = "notes_put_acl";

/// Register `notes_put_acl` with `title`/`body`/`secret`, provision the
/// table + gin index, and seed one row. Permissions: editor may update
/// `{title, body}` and read `{title, body}`; reader may read all three.
async fn seed_notes_put_acl(app: &TestApp) -> Uuid {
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

    let manager = kernel::db::schema_manager(&app.pool);
    manager
        .ensure_table(RESOURCE)
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index(RESOURCE)
        .await
        .expect("ensure_data_gin_index");

    let fields = Fields::new(Arc::clone(&db));
    let resource_fields = ResourceFields::new(Arc::clone(&db));
    for name in ["title", "body", "secret"] {
        let field = fields
            .create(CreateField {
                name: name.to_owned(),
                field_type: "string".to_owned(),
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

    let permissions = Permissions::new(app.db());
    permissions
        .create(CreatePermission {
            resource_id: resource.id,
            role: "editor".to_owned(),
            action: "update".to_owned(),
            fields: json!(["title", "body"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("seed editor update");
    permissions
        .create(CreatePermission {
            resource_id: resource.id,
            role: "editor".to_owned(),
            action: "read".to_owned(),
            fields: json!(["title", "body"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("seed editor read");
    permissions
        .create(CreatePermission {
            resource_id: resource.id,
            role: "reader".to_owned(),
            action: "read".to_owned(),
            fields: json!(["title", "body", "secret"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("seed reader read");

    let table = kernel::db::safe_table_name(RESOURCE);
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO \"{table}\" (data) VALUES (\
         jsonb_build_object('title', 'hello', 'body', 'keep-me', 'secret', 'classified')) \
         RETURNING id"
    )))
    .fetch_one(app.pg())
    .await
    .expect("seed row")
}

async fn load_data(app: &TestApp, id: Uuid) -> Value {
    let table = kernel::db::safe_table_name(RESOURCE);
    let raw: String = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT data::text FROM \"{table}\" WHERE id = $1"
    )))
    .bind(id)
    .fetch_one(app.pg())
    .await
    .expect("select data");
    serde_json::from_str(&raw).expect("parse data jsonb")
}

#[tokio::test]
async fn put_preserves_unwritable_fields() {
    let app = TestApp::spawn().await;
    let row_id = seed_notes_put_acl(&app).await;

    let (editor, _editor_id) = app
        .signup_with_role("Editor", &unique_email("editor"), PASSWORD, Some("editor"))
        .await;
    let (reader, _reader_id) = app
        .signup_with_role("Reader", &unique_email("reader"), PASSWORD, Some("reader"))
        .await;

    let item = app.url(&format!("/v1/{RESOURCE}/{row_id}"));

    step("editor_put_omitting_writable_body_keeps_secret");
    let put = editor
        .put(&item)
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": { "title": "updated" }
            }
        }))
        .send()
        .await
        .expect("editor put");
    assert_eq!(
        put.status(),
        200,
        "editor PUT of a writable subset must succeed: {:?}",
        put.text().await.ok()
    );

    step("stored_blob_clears_omitted_writable_keys_keeps_secret");
    let data = load_data(&app, row_id).await;
    assert_eq!(data["title"], json!("updated"));
    assert_eq!(data["secret"], json!("classified"));
    assert!(
        data.get("body").is_none() || data["body"].is_null(),
        "omitted writable field must be cleared: {data}"
    );

    step("reader_get_still_sees_secret");
    let get = reader.get(&item).send().await.expect("reader get");
    assert_eq!(get.status(), 200, "reader GET must succeed");
    let body: Value = get.json().await.expect("reader get json");
    assert_eq!(
        body["data"]["attributes"]["secret"],
        json!("classified"),
        "reader must still see the unwritable secret: {body}"
    );

    step("editor_patch_preserves_omitted_writable_and_unwritable_keys");
    let table = kernel::db::safe_table_name(RESOURCE);
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE \"{table}\" SET data = data || jsonb_build_object('body', 'keep-me') WHERE id = $1"
    )))
    .bind(row_id)
    .execute(app.pg())
    .await
    .expect("restore body");

    let patch = editor
        .patch(&item)
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": { "title": "patched" }
            }
        }))
        .send()
        .await
        .expect("editor patch");
    assert_eq!(
        patch.status(),
        200,
        "editor PATCH must succeed: {:?}",
        patch.text().await.ok()
    );

    let data = load_data(&app, row_id).await;
    assert_eq!(data["title"], json!("patched"));
    assert_eq!(data["body"], json!("keep-me"));
    assert_eq!(data["secret"], json!("classified"));

    step("reader_put_is_forbidden");
    let response = reader
        .put(&item)
        .json(&json!({
            "data": {
                "type": RESOURCE,
                "attributes": { "title": "nope" }
            }
        }))
        .send()
        .await
        .expect("reader put");
    assert_json_api_error(response, 403).await;
}
