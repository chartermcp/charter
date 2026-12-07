//! `eq` permission checks make the stamped field optional on create and
//! overwrite whatever the client sent (issue #240).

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

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};
use serde_json::json;
use tokio::net::TcpListener;

const LOCAL_PROFILE: charter_http::RuntimeProfile = charter_http::RuntimeProfile {
    app_env: charter_http::AppEnv::Test,
    loopback_bind: true,
};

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

#[tokio::test]
async fn create_omitting_an_eq_claim_field_stamps_the_caller_id() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "notes",
        false,
        &[
            FieldSpec::new("title", "string").required(),
            FieldSpec::new("author_id", "uuid").required(),
        ],
        &[
            PermSpec::new("user", "read", &["title", "author_id"]),
            PermSpec::new("user", "create", &["title", "author_id"]).with_checks(json!([{
                "field": "author_id",
                "operator": "eq",
                "claim": "id"
            }])),
        ],
    )
    .await;

    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .post(format!("{base_url}/v1/notes"))
        .header("Authorization", &bearer)
        .header("Content-Type", "application/vnd.api+json")
        .json(&json!({
            "data": {
                "type": "notes",
                "attributes": { "title": "hello" }
            }
        }))
        .send()
        .await
        .expect("POST create");

    let status = response.status();
    let body: serde_json::Value = response.json().await.expect("json body");
    assert_eq!(status, 201, "omitting an eq-check field must not 422: {body}");
    let expected_author = user_id.to_string();
    assert_eq!(
        body["data"]["attributes"]["author_id"].as_str(),
        Some(expected_author.as_str()),
        "stored author_id must be the caller: {body}"
    );
    assert_eq!(body["data"]["attributes"]["title"].as_str(), Some("hello"));
}

#[tokio::test]
async fn create_overwrites_a_forged_eq_claim_value() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "notes",
        false,
        &[
            FieldSpec::new("title", "string").required(),
            FieldSpec::new("author_id", "uuid").required(),
        ],
        &[
            PermSpec::new("user", "read", &["title", "author_id"]),
            PermSpec::new("user", "create", &["title", "author_id"]).with_checks(json!([{
                "field": "author_id",
                "operator": "eq",
                "claim": "id"
            }])),
        ],
    )
    .await;

    let user_id = seed_user(pool).await;
    let forged = uuid::Uuid::new_v4();
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base_url = spawn(state).await;

    let response = reqwest::Client::new()
        .post(format!("{base_url}/v1/notes"))
        .header("Authorization", &bearer)
        .header("Content-Type", "application/vnd.api+json")
        .json(&json!({
            "data": {
                "type": "notes",
                "attributes": {
                    "title": "forged",
                    "author_id": forged.to_string()
                }
            }
        }))
        .send()
        .await
        .expect("POST create");

    let status = response.status();
    let body: serde_json::Value = response.json().await.expect("json body");
    assert_eq!(status, 201, "{body}");
    let expected_author = user_id.to_string();
    assert_eq!(
        body["data"]["attributes"]["author_id"].as_str(),
        Some(expected_author.as_str()),
        "forged author_id must be replaced: {body}"
    );
}
