//! Resource MCP HTTP (`/v1/mcp`): Bearer `crt_…` auth reaches tool handlers.
//!
//! Regression for the task-local gap: `require_api_principal` scopes the actor
//! on the request task, but rmcp's session worker does not inherit it — the
//! session factory must bind the actor onto `ApiService`.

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

use serde_json::{Value, json};
use tokio::net::TcpListener;

use common::{FieldSpec, PermSpec, mint_api_key, register_resource, seed_user, start_db};

fn test_auth_config(base_url: &str) -> server::AuthConfig {
    server::AuthConfig {
        cookie_signing_key: vec![0; 64],
        token_signing_key: [0; 32],
        session_ttl: Duration::from_secs(60),
        access_token_ttl: Duration::from_secs(900),
        cookie_secure: false,
        email_password_enabled: true,
        require_email_verification: false,
        default_role: "user".into(),
        base_url: base_url.into(),
        trusted_origins: Vec::new(),
        password_policy: server::PasswordPolicy::default(),
        providers: server::OAuthProviders::default(),
        trusted_proxies: Vec::new(),
    }
}

async fn spawn_with_resource_mcp(state: server::AppState) -> String {
    let under_v1 = Some(server::mcp_api_router(&state));
    let app = server::router_with_v1_extra(state, under_v1);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("axum::serve");
    });
    format!("http://{address}")
}

async fn mcp_post(
    client: &reqwest::Client,
    base_url: &str,
    host: &str,
    bearer: &str,
    session_id: Option<&str>,
    body: Value,
) -> reqwest::Response {
    let mut req = client
        .post(format!("{base_url}/v1/mcp"))
        .header("Host", host)
        .header("Authorization", format!("Bearer {bearer}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(&body);
    if let Some(session_id) = session_id {
        req = req
            .header("mcp-session-id", session_id)
            .header("Mcp-Protocol-Version", "2025-06-18");
    }
    req.send().await.expect("mcp post")
}

#[tokio::test]
async fn v1_mcp_tool_call_with_crt_key_succeeds_authorization() {
    let db = start_db().await;
    let user_id = seed_user(&db.pool).await;
    let api_key = mint_api_key(&db.pool, user_id).await;

    register_resource(
        &db.pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "read", &["name"])],
    )
    .await;

    let widget_id = {
        let database: Arc<dyn kernel::db::Database> =
            Arc::new(kernel::db::Postgres::new(db.pool.clone()));
        database
            .insert("widgets", &json!({"name": "Widget One"}))
            .await
            .expect("insert widget")
            .id
    };

    // Public deployment host — must be on the MCP Host allowlist derived from
    // base_url (not only loopback).
    let state = server::AppState::with_auth_config(
        kernel::db::Pool::Postgres(db.pool.clone()),
        test_auth_config("https://api.example.com"),
    );
    let base_url = spawn_with_resource_mcp(state).await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("client");

    let host = "api.example.com";

    let init = mcp_post(
        &client,
        &base_url,
        host,
        &api_key,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "resource-mcp-test", "version": "0.0.0" }
            }
        }),
    )
    .await;
    let init_status = init.status();
    let session_id = init
        .headers()
        .get("mcp-session-id")
        .map(|v| v.to_str().unwrap().to_owned());
    let init_body = init.text().await.unwrap_or_default();
    assert_eq!(init_status, reqwest::StatusCode::OK, "{init_body}");
    let session_id = session_id.expect("mcp-session-id");

    let initialized = mcp_post(
        &client,
        &base_url,
        host,
        &api_key,
        Some(&session_id),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(
        initialized.status(),
        reqwest::StatusCode::ACCEPTED,
        "{}",
        initialized.text().await.unwrap_or_default()
    );

    let call = mcp_post(
        &client,
        &base_url,
        host,
        &api_key,
        Some(&session_id),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_record",
                "arguments": {
                    "table": "widgets",
                    "id": widget_id
                }
            }
        }),
    )
    .await;
    let status = call.status();
    let body = call.text().await.expect("call body");
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    assert!(
        !body.contains("authenticated API principal"),
        "session worker must see the actor bound at initialize, got: {body}"
    );
    assert!(
        body.contains("Widget One") || body.contains(&widget_id.to_string()),
        "authorized get_record should return the row, got: {body}"
    );
}

#[tokio::test]
async fn v1_mcp_tool_call_rejects_other_users_crt_key_on_session() {
    let db = start_db().await;
    let user_a = seed_user(&db.pool).await;
    let user_b = seed_user(&db.pool).await;
    let key_a = mint_api_key(&db.pool, user_a).await;
    let key_b = mint_api_key(&db.pool, user_b).await;

    register_resource(
        &db.pool,
        "widgets",
        false,
        &[FieldSpec::new("name", "string")],
        &[PermSpec::new("user", "read", &["name"])],
    )
    .await;

    let widget_id = {
        let database: Arc<dyn kernel::db::Database> =
            Arc::new(kernel::db::Postgres::new(db.pool.clone()));
        database
            .insert("widgets", &json!({"name": "Widget One"}))
            .await
            .expect("insert widget")
            .id
    };

    let state = server::AppState::with_auth_config(
        kernel::db::Pool::Postgres(db.pool.clone()),
        test_auth_config("https://api.example.com"),
    );
    let base_url = spawn_with_resource_mcp(state).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("client");
    let host = "api.example.com";

    let init = mcp_post(
        &client,
        &base_url,
        host,
        &key_a,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "resource-mcp-test", "version": "0.0.0" }
            }
        }),
    )
    .await;
    assert_eq!(init.status(), reqwest::StatusCode::OK);
    let session_id = init
        .headers()
        .get("mcp-session-id")
        .expect("mcp-session-id")
        .to_str()
        .expect("utf8")
        .to_owned();

    let initialized = mcp_post(
        &client,
        &base_url,
        host,
        &key_a,
        Some(&session_id),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(initialized.status(), reqwest::StatusCode::ACCEPTED);

    let mismatched = mcp_post(
        &client,
        &base_url,
        host,
        &key_b,
        Some(&session_id),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_record",
                "arguments": { "table": "widgets", "id": widget_id }
            }
        }),
    )
    .await;
    let mismatched_status = mismatched.status();
    let mismatched_body = mismatched.text().await.expect("body");
    assert_eq!(
        mismatched_status,
        reqwest::StatusCode::OK,
        "{mismatched_body}"
    );
    assert!(
        mismatched_body.contains("does not match this MCP session"),
        "user B must not act as session owner A, got: {mismatched_body}"
    );
    assert!(!mismatched_body.contains("Widget One"), "{mismatched_body}");

    let matched = mcp_post(
        &client,
        &base_url,
        host,
        &key_a,
        Some(&session_id),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_record",
                "arguments": { "table": "widgets", "id": widget_id }
            }
        }),
    )
    .await;
    let matched_status = matched.status();
    let matched_body = matched.text().await.expect("body");
    assert_eq!(matched_status, reqwest::StatusCode::OK, "{matched_body}");
    assert!(
        !matched_body.contains("does not match this MCP session"),
        "{matched_body}"
    );
    assert!(
        matched_body.contains("Widget One") || matched_body.contains(&widget_id.to_string()),
        "owner key must still succeed, got: {matched_body}"
    );
}

#[tokio::test]
async fn v1_mcp_rejects_disallowed_host() {
    let db = start_db().await;
    let user_id = seed_user(&db.pool).await;
    let api_key = mint_api_key(&db.pool, user_id).await;

    let state = server::AppState::with_auth_config(
        kernel::db::Pool::Postgres(db.pool.clone()),
        test_auth_config("https://api.example.com"),
    );
    let base_url = spawn_with_resource_mcp(state).await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("client");

    let response = mcp_post(
        &client,
        &base_url,
        "evil.example.net",
        &api_key,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "resource-mcp-test", "version": "0.0.0" }
            }
        }),
    )
    .await;
    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    let body = response.text().await.expect("body");
    assert!(body.contains("Host header is not allowed"), "{body}");
}

#[tokio::test]
async fn v1_mcp_requires_bearer() {
    let db = start_db().await;
    let state = server::AppState::with_auth_config(
        kernel::db::Pool::Postgres(db.pool.clone()),
        test_auth_config("http://localhost:3000"),
    );
    let base_url = spawn_with_resource_mcp(state).await;

    let client = reqwest::Client::new();
    let response = client
        .post(format!("{base_url}/v1/mcp"))
        .header("Host", "localhost")
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "resource-mcp-test", "version": "0.0.0" }
            }
        }))
        .send()
        .await
        .expect("post");
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
}
