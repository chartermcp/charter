//! Signed-in name update and account delete over `/api/auth/*`.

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

use reqwest::cookie::Jar;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::net::TcpListener;
use uuid::Uuid;

use common::start_db;

const LOCAL_PROFILE: charter_http::RuntimeProfile = charter_http::RuntimeProfile {
    app_env: charter_http::AppEnv::Test,
    loopback_bind: true,
};

const PASSWORD: &str = "correct-horse-battery-staple";

async fn spawn(state: charter_http::AppState) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(
            listener,
            charter_http::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("axum::serve");
    });
    format!("http://{address}")
}

fn cookie_client(base_url: &str) -> (reqwest::Client, Arc<Jar>) {
    let jar = Arc::new(Jar::default());
    let client = reqwest::Client::builder()
        .cookie_provider(Arc::clone(&jar))
        .cookie_store(true)
        .build()
        .expect("client");
    let _ = base_url;
    (client, jar)
}

async fn sign_up(client: &reqwest::Client, base_url: &str, email: &str, name: &str) -> Value {
    let response = client
        .post(format!("{base_url}/api/auth/sign-up/email"))
        .json(&json!({
            "name": name,
            "email": email,
            "password": PASSWORD,
        }))
        .send()
        .await
        .expect("sign-up");
    assert_eq!(response.status(), 200, "sign-up body: {:?}", response.text().await);
    response.json().await.expect("sign-up json")
}

#[tokio::test]
async fn signed_in_user_can_rename_and_delete_their_account() {
    let test_db = start_db().await;
    let state =
        charter_http::AppState::new(database::db::Pool::new(test_db.pool.clone()), LOCAL_PROFILE).expect("app state");
    let base_url = spawn(state).await;
    let (client, _jar) = cookie_client(&base_url);

    let email = format!("augusta-{}@example.test", Uuid::new_v4());
    let created = sign_up(&client, &base_url, &email, "Ada").await;
    let user_id = created["data"]["id"].as_str().expect("user id").to_owned();

    let whoami = client
        .get(format!("{base_url}/api/auth/whoami"))
        .send()
        .await
        .expect("whoami");
    assert_eq!(whoami.status(), 200);
    let whoami: Value = whoami.json().await.expect("whoami json");
    assert_eq!(whoami["data"]["attributes"]["name"], "Ada");

    let renamed = client
        .patch(format!("{base_url}/api/auth/whoami"))
        .json(&json!({ "name": "Augusta" }))
        .send()
        .await
        .expect("patch whoami");
    assert_eq!(renamed.status(), 200, "rename body: {:?}", renamed.text().await);
    let renamed: Value = renamed.json().await.expect("rename json");
    assert_eq!(renamed["data"]["id"], user_id);
    assert_eq!(renamed["data"]["attributes"]["name"], "Augusta");
    assert_eq!(renamed["data"]["attributes"]["email"], email);
    assert!(renamed["data"]["attributes"]["roles"].is_array());

    let blank = client
        .patch(format!("{base_url}/api/auth/whoami"))
        .json(&json!({ "name": "   " }))
        .send()
        .await
        .expect("blank name");
    assert_eq!(blank.status(), 422);

    let wrong = client
        .delete(format!("{base_url}/api/auth/me"))
        .json(&json!({ "currentPassword": "not-the-password" }))
        .send()
        .await
        .expect("wrong password delete");
    assert_eq!(wrong.status(), 401);
    let wrong: Value = wrong.json().await.expect("wrong json");
    assert_eq!(wrong["errors"][0]["code"], "invalid_credentials");

    let deleted = client
        .delete(format!("{base_url}/api/auth/me"))
        .json(&json!({ "currentPassword": PASSWORD }))
        .send()
        .await
        .expect("delete me");
    assert_eq!(deleted.status(), 200, "delete body: {:?}", deleted.text().await);
    let deleted: Value = deleted.json().await.expect("delete json");
    assert!(deleted["data"].is_null());
    assert_eq!(deleted["meta"]["success"], true);

    let after = client
        .get(format!("{base_url}/api/auth/whoami"))
        .send()
        .await
        .expect("whoami after delete");
    assert_eq!(after.status(), 401);
}

#[tokio::test]
async fn rename_and_delete_require_authentication() {
    let test_db = start_db().await;
    let state =
        charter_http::AppState::new(database::db::Pool::new(test_db.pool.clone()), LOCAL_PROFILE).expect("app state");
    let base_url = spawn(state).await;
    let client = reqwest::Client::new();

    let rename = client
        .patch(format!("{base_url}/api/auth/whoami"))
        .json(&json!({ "name": "Augusta" }))
        .send()
        .await
        .expect("anonymous patch");
    assert_eq!(rename.status(), 401);

    let delete = client
        .delete(format!("{base_url}/api/auth/me"))
        .json(&json!({ "currentPassword": PASSWORD }))
        .send()
        .await
        .expect("anonymous delete");
    assert_eq!(delete.status(), 401);
}

#[tokio::test]
async fn api_key_bearer_can_rename() {
    let test_db = start_db().await;
    let pool = &test_db.pool;
    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE).expect("app state");
    let base_url = spawn(state).await;

    let client = reqwest::Client::new();
    let email = format!("key-{}@example.test", Uuid::new_v4());
    let created = client
        .post(format!("{base_url}/api/auth/sign-up/email"))
        .json(&json!({
            "name": "Key User",
            "email": email,
            "password": PASSWORD,
        }))
        .send()
        .await
        .expect("sign-up");
    assert_eq!(created.status(), 200);
    let created: Value = created.json().await.expect("sign-up json");
    let api_key = created["meta"]["apiKey"].as_str().expect("api key").to_owned();

    let renamed = client
        .patch(format!("{base_url}/api/auth/whoami"))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&json!({ "name": "Bearer Name" }))
        .send()
        .await
        .expect("bearer patch");
    assert_eq!(renamed.status(), 200, "body: {:?}", renamed.text().await);
    let renamed: Value = renamed.json().await.expect("json");
    assert_eq!(renamed["data"]["attributes"]["name"], "Bearer Name");
}
