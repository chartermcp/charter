//! Built-in `auth_users` relation target (#243).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};
use database::db::{Database, Permissions, PermissionsFilter, Resources, UpdatePermission};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const LOCAL_PROFILE: charter_http::RuntimeProfile = charter_http::RuntimeProfile {
    app_env: charter_http::AppEnv::Test,
    loopback_bind: true,
};

async fn spawn(state: charter_http::AppState) -> String {
    let app = charter_http::router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("serve");
    });
    format!("http://{address}")
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client")
}

async fn json_get(client: &reqwest::Client, url: &str, bearer: &str) -> (reqwest::StatusCode, Value) {
    let res = client
        .get(url)
        .header("Authorization", format!("Bearer {bearer}"))
        .send()
        .await
        .expect("get");
    let status = res.status();
    let body = res.json().await.unwrap_or_else(|_| json!({}));
    (status, body)
}

#[tokio::test]
async fn relation_to_auth_users_accepts_signed_up_id_and_include_returns_name() {
    let db = start_db().await;
    let pool = &db.pool;
    let user_id = seed_user(pool).await;
    let key = mint_api_key(pool, user_id).await;

    register_resource(
        pool,
        "notes",
        false,
        &[
            FieldSpec::new("title", "string").required(),
            FieldSpec::new("author_id", "uuid")
                .required()
                .relation_named("auth_users", "author"),
        ],
        &[
            PermSpec::new("user", "create", &["title", "author_id"]),
            PermSpec::new("user", "read", &["title", "author_id"]),
        ],
    )
    .await;

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE).expect("app state");
    let base = spawn(state).await;
    let http = client();

    let create = http
        .post(format!("{base}/v1/notes"))
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/vnd.api+json")
        .json(&json!({
            "data": {
                "type": "notes",
                "attributes": {
                    "title": "Hello",
                    "author_id": user_id.to_string()
                }
            }
        }))
        .send()
        .await
        .expect("create");
    assert_eq!(create.status(), 201, "{}", create.text().await.unwrap_or_default());
    let created: Value = create.json().await.expect("json");
    let note_id = created["data"]["id"].as_str().expect("id");

    let (list_status, _) = json_get(&http, &format!("{base}/v1/auth_users"), &key).await;
    assert_eq!(list_status, 403);

    let (show_status, shown) = json_get(&http, &format!("{base}/v1/auth_users/{user_id}"), &key).await;
    assert_eq!(show_status, 200, "{shown}");
    assert_eq!(shown["data"]["type"], "auth_users");
    assert_eq!(shown["data"]["attributes"]["name"], "Test User");
    assert!(shown["data"]["attributes"].get("email").is_none());

    let (inc_status, doc) = json_get(&http, &format!("{base}/v1/notes/{note_id}?include=author"), &key).await;
    assert_eq!(inc_status, 200, "{doc}");
    let sideload = doc["included"].as_array().expect("included");
    assert_eq!(sideload.len(), 1);
    assert_eq!(sideload[0]["type"], "auth_users");
    assert_eq!(sideload[0]["id"], user_id.to_string());
    assert_eq!(sideload[0]["attributes"]["name"], "Test User");
    assert!(sideload[0]["attributes"].get("email").is_none());
}

#[tokio::test]
async fn auth_users_email_requires_permission_fields() {
    let db = start_db().await;
    let pool = &db.pool;
    let user_id = seed_user(pool).await;
    let key = mint_api_key(pool, user_id).await;

    let db_handle: Arc<dyn Database> = Arc::new(database::db::Postgres::new(pool.clone()));
    let resources = Resources::new(Arc::clone(&db_handle));
    let loaded = resources.find("auth_users").await.unwrap().expect("builtin");
    let permissions = Permissions::new(db_handle);
    let existing = permissions
        .list(PermissionsFilter {
            resource_id: Some(loaded.resource.id),
            role: Some("user".to_owned()),
        })
        .await
        .unwrap();
    let read = existing.into_iter().find(|p| p.action == "read").expect("seeded read");
    permissions
        .update(
            read.id,
            UpdatePermission {
                fields: Some(json!(["name", "email"])),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE).expect("app state");
    let base = spawn(state).await;
    let http = client();

    let (status, shown) = json_get(&http, &format!("{base}/v1/auth_users/{user_id}"), &key).await;
    assert_eq!(status, 200, "{shown}");
    assert_eq!(shown["data"]["attributes"]["name"], "Test User");
    assert!(
        shown["data"]["attributes"]["email"]
            .as_str()
            .unwrap()
            .contains("@example.com")
    );
}

async fn delete_seeded_auth_users_read(pool: &sqlx::PgPool) {
    let db_handle: Arc<dyn Database> = Arc::new(database::db::Postgres::new(pool.clone()));
    let resources = Resources::new(Arc::clone(&db_handle));
    let loaded = resources.find("auth_users").await.unwrap().expect("builtin");
    let permissions = Permissions::new(db_handle);
    let existing = permissions
        .list(PermissionsFilter {
            resource_id: Some(loaded.resource.id),
            role: Some("user".to_owned()),
        })
        .await
        .unwrap();
    for perm in existing.into_iter().filter(|p| p.action == "read") {
        permissions.delete(perm.id).await.expect("delete seeded read");
    }
}

#[tokio::test]
async fn include_self_auth_users_works_without_seeded_permission() {
    let db = start_db().await;
    let pool = &db.pool;
    let user_id = seed_user(pool).await;
    let key = mint_api_key(pool, user_id).await;
    delete_seeded_auth_users_read(pool).await;

    register_resource(
        pool,
        "notes",
        false,
        &[
            FieldSpec::new("title", "string").required(),
            FieldSpec::new("author_id", "uuid")
                .required()
                .relation_named("auth_users", "author"),
        ],
        &[
            PermSpec::new("user", "create", &["title", "author_id"]),
            PermSpec::new("user", "read", &["title", "author_id"]),
        ],
    )
    .await;

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE).expect("app state");
    let base = spawn(state).await;
    let http = client();

    let (show_status, shown) = json_get(&http, &format!("{base}/v1/auth_users/{user_id}"), &key).await;
    assert_eq!(show_status, 200, "{shown}");
    assert_eq!(shown["data"]["attributes"]["name"], "Test User");
    assert!(shown["data"]["attributes"].get("email").is_none());

    let create = http
        .post(format!("{base}/v1/notes"))
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/vnd.api+json")
        .json(&json!({
            "data": {
                "type": "notes",
                "attributes": {
                    "title": "Mine",
                    "author_id": user_id.to_string()
                }
            }
        }))
        .send()
        .await
        .expect("create");
    assert_eq!(create.status(), 201, "{}", create.text().await.unwrap_or_default());
    let created: Value = create.json().await.expect("json");
    let note_id = created["data"]["id"].as_str().expect("id");

    let (inc_status, doc) = json_get(&http, &format!("{base}/v1/notes/{note_id}?include=author"), &key).await;
    assert_eq!(inc_status, 200, "{doc}");
    let sideload = doc["included"].as_array().expect("included");
    assert_eq!(sideload.len(), 1, "{doc}");
    assert_eq!(sideload[0]["type"], "auth_users");
    assert_eq!(sideload[0]["id"], user_id.to_string());
    assert_eq!(sideload[0]["attributes"]["name"], "Test User");
    assert!(sideload[0]["attributes"].get("email").is_none());
}

#[tokio::test]
async fn include_non_self_auth_users_denied_without_permission() {
    let db = start_db().await;
    let pool = &db.pool;
    let caller_id = seed_user(pool).await;
    let other_id = seed_user(pool).await;
    let key = mint_api_key(pool, caller_id).await;
    delete_seeded_auth_users_read(pool).await;

    register_resource(
        pool,
        "notes",
        false,
        &[
            FieldSpec::new("title", "string").required(),
            FieldSpec::new("author_id", "uuid")
                .required()
                .relation_named("auth_users", "author"),
        ],
        &[
            PermSpec::new("user", "create", &["title", "author_id"]),
            PermSpec::new("user", "read", &["title", "author_id"]),
        ],
    )
    .await;

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE).expect("app state");
    let base = spawn(state).await;
    let http = client();

    let (other_status, _) = json_get(&http, &format!("{base}/v1/auth_users/{other_id}"), &key).await;
    assert_eq!(other_status, 404, "other account must stay hidden without a Read grant");

    let create = http
        .post(format!("{base}/v1/notes"))
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/vnd.api+json")
        .json(&json!({
            "data": {
                "type": "notes",
                "attributes": {
                    "title": "About them",
                    "author_id": other_id.to_string()
                }
            }
        }))
        .send()
        .await
        .expect("create");
    assert_eq!(create.status(), 201, "{}", create.text().await.unwrap_or_default());
    let created: Value = create.json().await.expect("json");
    let note_id = created["data"]["id"].as_str().expect("id");

    let (inc_status, doc) = json_get(&http, &format!("{base}/v1/notes/{note_id}?include=author"), &key).await;
    assert_eq!(inc_status, 200, "{doc}");
    assert!(
        doc["included"].as_array().is_none_or(Vec::is_empty),
        "non-self author must not sideload without a Read grant: {doc}"
    );
    let author = &doc["data"]["relationships"]["author"]["data"];
    assert!(
        author.is_null(),
        "non-self author linkage must be null without a Read grant: {doc}"
    );
}
