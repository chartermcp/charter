//! End-to-end coverage for `mcp_server::DatabaseService::to_http()`: the same `/mcp`
//! composition `Server::run` mounts, driven by a real `rmcp` streamable-HTTP client
//! rather than calling tool methods in-process. Boots its own Postgres testcontainer
//! and router (`crates/server/tests/telemetry.rs`'s `spawn`/`serve` pattern), since
//! `TestApp` never mounts the MCP router.
//!
//! `server::router` is merged in alongside the MCP router so `grant_permission`'s
//! effect can be checked against a real `/v1/{resource}` request, the same way a
//! caller of both surfaces would observe it.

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

use db::auth::{ApiKeyOwner, ApiKeys, CreateApiKey, CreateUser, Users};
use db::{CreateField, CreateResource, Database, Fields, Manager, Resources};
use integration_tests::raw_postgres;
use rmcp::model::{CallToolRequestParams, ClientInfo, JsonObject};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, ServiceExt, service::RunningService};
use serde_json::{Value, json};
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use uuid::Uuid;

struct DbHarness {
    pool: db::Pool,
    _container: ContainerAsync<Postgres>,
}

async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres(&[]).await;
    DbHarness {
        pool,
        _container: container,
    }
}

/// Boot `server::router` merged with the `/mcp` tool router on one ephemeral port —
/// the same composition `Server::run` performs in production — and return the base
/// URL plus a raw `Database` port for out-of-band assertions.
async fn spawn(pool: db::Pool) -> (String, Arc<dyn Database>) {
    let state = server::AppState::new(pool);
    let db = state.db();
    let app = server::router(state.clone()).merge(server::mcp_router(&state));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });

    (format!("http://{addr}"), db)
}

/// Connect an MCP client to `base_url`'s `/mcp` endpoint.
async fn mcp_client(base_url: &str) -> RunningService<RoleClient, ClientInfo> {
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("{base_url}/mcp")),
    );
    ClientInfo::default()
        .serve(transport)
        .await
        .expect("mcp client connects and initializes")
}

fn args(value: Value) -> JsonObject {
    let Value::Object(map) = value else {
        panic!("tool arguments must be a JSON object, got {value}");
    };
    map
}

/// Call `tool` and return its `structured_content`, asserting the call didn't itself
/// fail (`is_error`) — every tool in this surface returns `Json<T>`, which always
/// populates `structured_content` on success.
async fn call_tool(
    client: &RunningService<RoleClient, ClientInfo>,
    tool: &'static str,
    arguments: Value,
) -> Value {
    let result = client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args(arguments)))
        .await
        .unwrap_or_else(|e| panic!("{tool} call transport error: {e}"));
    assert_ne!(
        result.is_error,
        Some(true),
        "{tool} returned a tool error: {result:?}"
    );
    let debug = format!("{result:?}");
    result
        .structured_content
        .unwrap_or_else(|| panic!("{tool} result carries no structured_content: {debug}"))
}

/// Seed a resource with a `name` field and no permissions, plus its physical data
/// table — the same shape `create_resource`/`create_field` build, minus the round
/// trip, so tests that aren't specifically about those two tools can seed faster.
async fn seed_resource(db: &Arc<dyn Database>, pool: &db::Pool, name: &str) -> Uuid {
    let resource = Resources::new(Arc::clone(db))
        .create(CreateResource {
            name: name.to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");

    Manager::new(pool.clone())
        .ensure_table(name)
        .await
        .expect("create data table");

    Fields::new(Arc::clone(db))
        .create(CreateField {
            resource_id: resource.id,
            name: "name".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        })
        .await
        .expect("create name field");

    resource.id
}

/// Seed a user with `role` and mint a usable API key, mirroring
/// `TestApp::signup_with_role` minus the HTTP round trip (no `TestApp` here).
async fn seed_user_with_role(db: &Arc<dyn Database>, role: &str) -> String {
    let user = Users::new(Arc::clone(db))
        .create(CreateUser {
            name: "MCP Test User".to_owned(),
            email: format!("mcp-user-{}@example.test", Uuid::new_v4()),
            email_verified: Some(true),
            role: Some(role.to_owned()),
            ..Default::default()
        })
        .await
        .expect("create user");

    let plaintext = server::tokens::random_api_key(server::tokens::DEFAULT_API_KEY_PREFIX);
    ApiKeys::new(Arc::clone(db))
        .create(CreateApiKey {
            owner: ApiKeyOwner::User(user.id),
            name: Some("mcp test key".to_owned()),
            token_prefix: server::tokens::key_prefix_hint(&plaintext, 6),
            token_hash: server::tokens::hash_api_key(&plaintext),
            expires_at: None,
        })
        .await
        .expect("create api key");
    plaintext
}

#[tokio::test]
async fn create_resource_persists_a_resources_row() {
    let harness = fresh_db().await;
    let (base_url, db) = spawn(harness.pool.clone()).await;
    let client = mcp_client(&base_url).await;

    let name = format!("widgets_{}", Uuid::new_v4().simple());
    let structured = call_tool(
        &client,
        "create_resource",
        json!({ "name": name, "description": "Widget catalog" }),
    )
    .await;
    assert_eq!(structured["name"].as_str(), Some(name.as_str()));
    assert_eq!(structured["enabled"].as_bool(), Some(true));

    // The tool's own response is not the source of truth — check the row landed.
    let found = Resources::new(Arc::clone(&db))
        .find(&name)
        .await
        .expect("find resource")
        .expect("resource row exists after create_resource");
    assert_eq!(found.resource.name, name);
    assert_eq!(
        found.resource.description.as_deref(),
        Some("Widget catalog")
    );

    drop(client.cancel().await);
}

#[tokio::test]
async fn grant_permission_lets_a_previously_denied_caller_succeed() {
    let harness = fresh_db().await;
    let (base_url, db) = spawn(harness.pool.clone()).await;
    let client = mcp_client(&base_url).await;

    let resource_name = format!("gadgets_{}", Uuid::new_v4().simple());
    seed_resource(&db, &harness.pool, &resource_name).await;
    let token = seed_user_with_role(&db, "member").await;

    let http = reqwest::Client::new();
    let before = http
        .get(format!("{base_url}/v1/{resource_name}"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("before request");
    assert_eq!(
        before.status(),
        403,
        "no permission granted yet, so the member role should be denied"
    );

    call_tool(
        &client,
        "grant_permission",
        json!({
            "resource": resource_name,
            "role": "member",
            "action": "read",
            "fields": ["name"],
        }),
    )
    .await;

    let after = http
        .get(format!("{base_url}/v1/{resource_name}"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("after request");
    assert_eq!(
        after.status(),
        200,
        "the same caller should now succeed after grant_permission"
    );

    drop(client.cancel().await);
}

#[tokio::test]
async fn list_records_and_get_record_return_a_seeded_row() {
    let harness = fresh_db().await;
    let (base_url, db) = spawn(harness.pool.clone()).await;
    let client = mcp_client(&base_url).await;

    let resource_name = format!("contacts_{}", Uuid::new_v4().simple());
    seed_resource(&db, &harness.pool, &resource_name).await;
    let seeded = db
        .insert(&resource_name, &json!({ "name": "Ada Lovelace" }))
        .await
        .expect("seed a row directly through the db port");

    let listed = call_tool(&client, "list_records", json!({ "table": resource_name })).await;
    assert_eq!(listed["table"].as_str(), Some(resource_name.as_str()));
    assert_eq!(listed["returned"].as_u64(), Some(1));
    let records = listed["records"].as_array().expect("records array");
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0]["id"].as_str(),
        Some(seeded.id.to_string().as_str())
    );
    assert_eq!(records[0]["data"]["name"].as_str(), Some("Ada Lovelace"));

    let got = call_tool(
        &client,
        "get_record",
        json!({ "table": resource_name, "id": seeded.id }),
    )
    .await;
    assert_eq!(got["found"].as_bool(), Some(true));
    assert_eq!(
        got["record"]["id"].as_str(),
        Some(seeded.id.to_string().as_str())
    );
    assert_eq!(got["record"]["data"]["name"].as_str(), Some("Ada Lovelace"));

    let missing = call_tool(
        &client,
        "get_record",
        json!({ "table": resource_name, "id": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(missing["found"].as_bool(), Some(false));
    assert!(missing["record"].is_null());

    drop(client.cancel().await);
}
