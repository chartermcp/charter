//! `kernel::v1::Runtime` against real Postgres and SQLite: one statement joins
//! the registry, the API key's user role, the permission, and the data table.
//!
//! Also covers the live HTTP `/v1` mount (full-parity records Tower service).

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

use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use integration_tests::{TestApp, ensure_field, raw_sqlite};
use kernel::Pool;
use kernel::db::auth::{ApiKeys, CreateApiKey, CreateUser, Users};
use kernel::db::{
    AttachField, CreateField, CreatePermission, CreateResource, Permissions, ResourceFields,
    Resources, schema_manager,
};
use kernel::v1::Runtime;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
async fn role_scoped_bearer_list_and_show_on_sqlite() {
    let pool = raw_sqlite().await;
    assert_role_scoped_reads(pool).await;
}

#[tokio::test]
async fn role_scoped_bearer_list_and_show_on_postgres() {
    let app = TestApp::spawn().await;
    assert_role_scoped_reads(app.pool.clone()).await;
}

async fn assert_role_scoped_reads(pool: Pool) {
    let db = kernel::db::database_for_pool(&pool, otel::noop());
    let name = format!("tw{}", Uuid::new_v4().simple());
    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: name.clone(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");
    schema_manager(&pool)
        .ensure_table(&name)
        .await
        .expect("provision data table");

    let reader = Users::new(Arc::clone(&db))
        .create(CreateUser {
            name: "reader".into(),
            email: format!("reader-{name}@example.com"),
            email_verified: Some(true),
            role: Some("reader".into()),
            ..Default::default()
        })
        .await
        .expect("create reader");
    let stranger = Users::new(Arc::clone(&db))
        .create(CreateUser {
            name: "stranger".into(),
            email: format!("stranger-{name}@example.com"),
            email_verified: Some(true),
            role: Some("stranger".into()),
            ..Default::default()
        })
        .await
        .expect("create stranger");

    Permissions::new(Arc::clone(&db))
        .create(CreatePermission {
            resource_id: resource.id,
            role: "reader".into(),
            action: "read".into(),
            fields: json!(["title"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("grant reader");

    let reader_token = "crt_reader_token";
    let stranger_token = "crt_stranger_token";
    ApiKeys::new(Arc::clone(&db))
        .create(CreateApiKey {
            user_id: reader.id,
            name: Some("reader".into()),
            token_prefix: "crt_re".into(),
            token_hash: server::tokens::hash_api_key(reader_token),
            expires_at: None,
        })
        .await
        .expect("reader key");
    ApiKeys::new(Arc::clone(&db))
        .create(CreateApiKey {
            user_id: stranger.id,
            name: Some("stranger".into()),
            token_prefix: "crt_st".into(),
            token_hash: server::tokens::hash_api_key(stranger_token),
            expires_at: None,
        })
        .await
        .expect("stranger key");

    let row_id = db
        .insert(&name, &json!({"title": "Sample", "secret": "hidden"}))
        .await
        .expect("seed row")
        .id;

    let runtime = Runtime::new(pool);
    let list = call(&runtime, "GET", &format!("/v1/{name}"), Some(reader_token)).await;
    assert_eq!(list.0, StatusCode::OK, "{}", list.1);
    assert_eq!(list.1["data"][0]["attributes"]["title"], "Sample");
    assert!(list.1["data"][0]["attributes"].get("secret").is_none());

    let denied = call(
        &runtime,
        "GET",
        &format!("/v1/{name}"),
        Some(stranger_token),
    )
    .await;
    assert_eq!(denied.0, StatusCode::FORBIDDEN);

    let unknown_key = call(&runtime, "GET", &format!("/v1/{name}"), Some("crt_nope")).await;
    assert_eq!(unknown_key.0, StatusCode::UNAUTHORIZED);

    let missing = call(&runtime, "GET", "/v1/does_not_exist", Some(reader_token)).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);

    let show = call(
        &runtime,
        "GET",
        &format!("/v1/{name}/{row_id}"),
        Some(reader_token),
    )
    .await;
    assert_eq!(show.0, StatusCode::OK);
    assert_eq!(show.1["data"]["id"], row_id.to_string());
    assert_eq!(show.1["data"]["attributes"]["title"], "Sample");
    assert!(show.1["data"]["attributes"].get("secret").is_none());

    let absent = call(
        &runtime,
        "GET",
        &format!("/v1/{name}/{}", Uuid::new_v4()),
        Some(reader_token),
    )
    .await;
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
}

/// Live HTTP mount serves full-parity `/v1` (reads and writes).
#[tokio::test]
async fn http_router_serves_v1_bearer_reads_and_writes() {
    let app = TestApp::spawn().await;
    let pool = app.pool.clone();
    let db = kernel::db::database_for_pool(&pool, otel::noop());
    let name = format!("th{}", Uuid::new_v4().simple());
    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: name.clone(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");
    schema_manager(&pool)
        .ensure_table(&name)
        .await
        .expect("provision data table");

    let title = ensure_field(
        &db,
        CreateField {
            name: "title".into(),
            field_type: "string".into(),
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
        .expect("attach title");

    let reader = Users::new(Arc::clone(&db))
        .create(CreateUser {
            name: "reader".into(),
            email: format!("reader-{name}@example.com"),
            email_verified: Some(true),
            role: Some("reader".into()),
            ..Default::default()
        })
        .await
        .expect("create reader");
    Permissions::new(Arc::clone(&db))
        .create(CreatePermission {
            resource_id: resource.id,
            role: "reader".into(),
            action: "read".into(),
            fields: json!(["title"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("grant reader");
    Permissions::new(Arc::clone(&db))
        .create(CreatePermission {
            resource_id: resource.id,
            role: "reader".into(),
            action: "create".into(),
            fields: json!(["title"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("grant create");

    let reader_token = "crt_http_reader";
    ApiKeys::new(Arc::clone(&db))
        .create(CreateApiKey {
            user_id: reader.id,
            name: Some("reader".into()),
            token_prefix: "crt_ht".into(),
            token_hash: server::tokens::hash_api_key(reader_token),
            expires_at: None,
        })
        .await
        .expect("reader key");

    db.insert(&name, &json!({"title": "Via HTTP", "secret": "x"}))
        .await
        .expect("seed row");

    let list = app
        .client
        .get(app.url(&format!("/v1/{name}")))
        .header(header::AUTHORIZATION, format!("Bearer {reader_token}"))
        .send()
        .await
        .expect("list");
    assert_eq!(list.status(), StatusCode::OK, "HTTP /v1 must serve records");
    let body: Value = list.json().await.expect("json");
    assert_eq!(body["data"][0]["attributes"]["title"], "Via HTTP");
    assert!(body["data"][0]["attributes"].get("secret").is_none());

    // Writes go through the same full-parity mount (not one-SQL 501).
    let create = app
        .client
        .post(app.url(&format!("/v1/{name}")))
        .header(header::AUTHORIZATION, format!("Bearer {reader_token}"))
        .header(header::CONTENT_TYPE, "application/vnd.api+json")
        .json(&json!({"data":{"type": name, "attributes":{"title":"created"}}}))
        .send()
        .await
        .expect("create");
    assert_eq!(create.status(), StatusCode::CREATED, "{}", create.status());
}

/// Missing resource on the live `/v1` mount is JSON:API 404.
#[tokio::test]
async fn http_router_v1_missing_resource_is_not_found() {
    let app = TestApp::spawn().await;
    let response = app
        .client
        .get(app.url("/v1/definitely_missing_resource_zz"))
        .send()
        .await
        .expect("get");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["errors"][0]["code"], "not_found");
}

async fn call(
    runtime: &Runtime,
    method: &str,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = runtime
        .clone()
        .oneshot(builder.body(()).expect("build request"))
        .await
        .expect("service is infallible");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, body)
}
