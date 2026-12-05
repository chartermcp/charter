//! Server-Sent Events on `GET /v1/{resource}` with `Accept: text/event-stream`.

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

use std::time::Duration;

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};
use futures_util::StreamExt;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::time::timeout;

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
async fn collection_sse_sends_snapshot_then_created_event() {
    let test_db = start_db().await;
    let pool = &test_db.pool;

    register_resource(
        pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[
            PermSpec::new("user", "read", &["name"]),
            PermSpec::new("user", "create", &["name"]),
        ],
    )
    .await;

    let user_id = seed_user(pool).await;
    let bearer = format!("Bearer {}", mint_api_key(pool, user_id).await);

    let state = charter_http::AppState::new(database::db::Pool::new(pool.clone()), LOCAL_PROFILE)
        .expect("auth config from env");
    let base_url = spawn(state).await;

    let client = reqwest::Client::new();
    let response = client
        .get(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .header("Accept", "text/event-stream")
        .send()
        .await
        .expect("SSE GET starts");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/event-stream")
    );

    let mut bytes = response.bytes_stream();
    let mut buffer = String::new();

    // Snapshot should arrive without another write.
    let snapshot = timeout(Duration::from_secs(5), async {
        loop {
            let chunk = bytes.next().await.expect("stream open").expect("chunk ok");
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            if buffer.contains("event: snapshot") && buffer.contains("\n\n") {
                return buffer.clone();
            }
        }
    })
    .await
    .expect("snapshot within timeout");
    assert!(
        snapshot.contains("event: snapshot"),
        "expected snapshot event, got: {snapshot}"
    );

    // Create a row on a second client; the open stream should see widgets.created.
    let create = client
        .post(format!("{base_url}/v1/widgets"))
        .header("Authorization", &bearer)
        .header("Content-Type", "application/vnd.api+json")
        .json(&json!({
            "data": {
                "type": "widgets",
                "attributes": { "name": "Streamed" }
            }
        }))
        .send()
        .await
        .expect("POST create");
    assert_eq!(create.status(), 201);

    let created = timeout(Duration::from_secs(5), async {
        loop {
            let chunk = bytes.next().await.expect("stream open").expect("chunk ok");
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            if buffer.contains("event: widgets.created") {
                return buffer.clone();
            }
        }
    })
    .await
    .expect("created event within timeout");
    assert!(
        created.contains("\"name\":\"Streamed\"") || created.contains("Streamed"),
        "lifecycle payload should include the new attributes: {created}"
    );
}
