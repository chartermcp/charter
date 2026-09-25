//! End-to-end coverage for `mcp_server::DatabaseService::to_http()`: the same `/mcp`
//! composition `Server::run` mounts, driven by a real `rmcp` streamable-HTTP client
//! rather than calling tool methods in-process. Uses `TestApp` (via
//! `SpawnOptions::mcp_enabled`) so control-plane JWTs mint the same way every other
//! control-plane scenario does — `/mcp` sits behind `require_admin`, so nothing here
//! can connect without one.
//!
//! `server::router` is merged in by `TestApp` alongside the MCP router so
//! `grant_permission`'s effect can be checked against a real `/v1/{resource}` request,
//! the same way a caller of both surfaces would observe it.
//!
//! Two client builders are kept side by side deliberately: [`mcp_client`] negotiates
//! the 2026-07-28 `server/discover` lifecycle, and [`legacy_mcp_client`] speaks the
//! older `initialize` handshake. Charter promises to serve both, so both get exercised.
//!
//! `mcp_tool_surface` chains the default-options scenarios onto one `TestApp` /
//! Postgres testcontainer. `strict_mode_rejects_a_legacy_client` needs a differently
//! configured router (`mcp_strict: true`), so it keeps its own container.
//!
//! `get_record`/`list_records` act as the role set by `CHARTER_MCP_ROLE`
//! (`mcp_server::DatabaseService::mcp_role`), which nothing in this harness's
//! router wiring configures, so both refuse over this real HTTP-mounted
//! surface by default — see `step_list_records_and_get_record_refuse_without_a_configured_role`.
//! The permission/field-projection/row-filter enforcement that role gating
//! unlocks is covered where it can be driven without a live role: the
//! `#[cfg(test)]` module in `crates/mcp_server/src/service/mod.rs`.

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

use integration_tests::{SpawnOptions, TestApp, ensure_field, step, unique_email};
use kernel::db::auth::{ApiKeys, CreateApiKey, CreateUser, Users};
use kernel::db::{AttachField, CreateField, CreateResource, Fields, ResourceFields, Resources};
use rmcp::model::{
    CallToolRequestParams, ClientInfo, JsonObject, ProtocolVersion, RequestMetaObject,
};
use rmcp::service::{ClientLifecycleMode, ClientServiceExt};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, service::RunningService};
use serde_json::{Value, json};
use uuid::Uuid;

/// Connect to `base_url`'s `/mcp` endpoint, authenticated as `admin_jwt`, negotiating
/// the 2026-07-28 `server/discover` lifecycle.
///
/// `ClientInfo::default().serve(transport)` (the old shape of this helper) only ever
/// speaks the legacy `initialize` handshake — `ProtocolVersion::LATEST` in rmcp 3.x is
/// still `V_2025_11_25` — so a suite built on it would pass while silently never
/// exercising 2026-07-28 at all. `serve_with_lifecycle` with `Discover` is what
/// actually drives `server/discover`.
async fn mcp_client(base_url: &str, admin_jwt: &str) -> RunningService<RoleClient, ClientInfo> {
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("{base_url}/mcp"))
            .auth_header(admin_jwt),
    );
    ClientInfo::default()
        .serve_with_lifecycle(
            transport,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .expect("mcp client connects and negotiates 2026-07-28")
}

/// Like [`mcp_client`], but speaks the legacy `initialize` handshake instead of
/// `server/discover` — proves the server still serves clients that haven't adopted
/// the newer discovery lifecycle.
async fn legacy_mcp_client(
    base_url: &str,
    admin_jwt: &str,
) -> RunningService<RoleClient, ClientInfo> {
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(format!("{base_url}/mcp"))
            .auth_header(admin_jwt),
    );
    ClientInfo::default()
        .serve_with_lifecycle(transport, ClientLifecycleMode::Initialize)
        .await
        .expect("legacy mcp client connects and initializes")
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

/// Call `tool` expecting it to be refused, e.g. `get_record`/`list_records`
/// without a configured `CHARTER_MCP_ROLE`. `ErrorData` returned from a tool
/// method (as opposed to `Ok(CallToolResult { is_error: Some(true), .. })`)
/// surfaces to the client as a JSON-RPC error, so this asserts `Err` rather
/// than inspecting a successful call's `is_error` flag — same as
/// `strict_mode_rejects_a_legacy_client`'s `create_resource` assertion below.
async fn call_tool_expect_error(
    client: &RunningService<RoleClient, ClientInfo>,
    tool: &'static str,
    arguments: Value,
) {
    let result = client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args(arguments)))
        .await;
    assert!(
        result.is_err(),
        "{tool} should have been refused, got: {result:?}"
    );
}

/// Call `tool` expecting it to be refused either way the surface can refuse, and
/// return the refusal text.
///
/// A rejected call arrives in one of two shapes: a schema violation (a missing
/// required argument) fails before the tool body and comes back in-band as
/// `Ok(CallToolResult { is_error: Some(true), .. })`, while an `ErrorData` the
/// body itself returns surfaces as a JSON-RPC `Err`. A `confirm` gate produces
/// one of each depending on whether the caller omitted the field or passed
/// `false`, so asserting only one shape would miss half the gate.
async fn call_tool_expect_refusal(
    client: &RunningService<RoleClient, ClientInfo>,
    tool: &'static str,
    arguments: Value,
) -> String {
    let result = client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args(arguments)))
        .await;
    match result {
        Err(err) => err.to_string(),
        Ok(call) => {
            assert_eq!(
                call.is_error,
                Some(true),
                "{tool} should have been refused, got: {call:?}"
            );
            format!("{:?}", call.content)
        }
    }
}

/// Seed a resource with a `name` field and no permissions — the same shape
/// `create_resource`/`create_field` build, minus the round trip, so tests that
/// aren't specifically about those two tools can seed faster. `create` provisions
/// the physical data table itself, so there is no separate `ensure_table` here.
async fn seed_resource(app: &TestApp, name: &str) -> Uuid {
    let db = app.db();
    let resource = Resources::new(Arc::clone(&db))
        .create(CreateResource {
            name: name.to_owned(),
            enabled: Some(true),
            allow_anonymous_access: Some(false),
            ..Default::default()
        })
        .await
        .expect("create resource");

    let field = ensure_field(
        &db,
        CreateField {
            name: "name".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        },
    )
    .await;
    ResourceFields::new(Arc::clone(&db))
        .attach(AttachField {
            resource_id: resource.id,
            field_id: field.id,
            ..Default::default()
        })
        .await
        .expect("attach name field");

    resource.id
}

/// Whether the physical data table backing `resource` is still there.
///
/// Answered from `pg_catalog` rather than the `resources` row, so a
/// `DROP TABLE` the metadata no longer mentions is still visible.
async fn physical_table_exists(app: &TestApp, resource: &str) -> bool {
    sqlx::query_scalar::<_, Option<String>>("SELECT to_regclass($1)::text")
        .bind(resource)
        .fetch_one(app.pg())
        .await
        .expect("to_regclass lookup succeeds")
        .is_some()
}

/// Seed a user with `role` and mint a usable API key, mirroring
/// `TestApp::signup_with_role` minus the HTTP round trip (no session, just a role
/// and a bearer key) — what `grant_permission_lets_a_previously_denied_caller_succeed`
/// needs to prove the `/v1/{resource}` side of the grant, and specific enough to this
/// scenario that it doesn't belong in the shared harness.
async fn seed_user_with_role(app: &TestApp, role: &str) -> String {
    let db = app.db();
    let user = Users::new(Arc::clone(&db))
        .create(CreateUser {
            name: "MCP Test User".to_owned(),
            email: unique_email("mcp-user"),
            email_verified: Some(true),
            role: Some(role.to_owned()),
            ..Default::default()
        })
        .await
        .expect("create user");

    let plaintext = server::tokens::random_api_key(server::tokens::DEFAULT_API_KEY_PREFIX);
    ApiKeys::new(Arc::clone(&db))
        .create(CreateApiKey {
            user_id: user.id,
            name: Some("mcp test key".to_owned()),
            token_prefix: server::tokens::key_prefix_hint(&plaintext, 6),
            token_hash: server::tokens::hash_api_key(&plaintext),
            expires_at: None,
        })
        .await
        .expect("create api key");
    plaintext
}

async fn step_mcp_endpoint_rejects_an_unauthenticated_request(app: &TestApp) {
    step("mcp_endpoint_rejects_an_unauthenticated_request");

    let response = reqwest::Client::new()
        .post(app.url("/mcp"))
        .send()
        .await
        .expect("request completes");

    assert_eq!(response.status(), 401);
}

/// This is the test the whole migration hinges on: it fails if the client ever
/// silently regresses to the legacy `initialize` handshake, since only a real
/// `server/discover` round trip populates `DiscoverResult::supported_versions` and
/// the `_meta`-carried server identity this test reads.
async fn step_discover_advertises_2026_07_28_and_the_charter_identity(
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("discover_advertises_2026_07_28_and_the_charter_identity");

    // The session itself negotiated this version during `serve_with_lifecycle` —
    // checking it directly proves the *live connection* is 2026-07-28, not just that
    // the server would have offered it.
    let peer_info = client
        .peer_info()
        .expect("peer info recorded once the client has connected");
    assert_eq!(peer_info.protocol_version, ProtocolVersion::V_2026_07_28);

    let discovered = client
        .discover(RequestMetaObject::new())
        .await
        .expect("server/discover succeeds");
    assert!(
        discovered
            .supported_versions
            .contains(&ProtocolVersion::V_2026_07_28),
        "server should advertise 2026-07-28 among its supported versions: {:?}",
        discovered.supported_versions
    );
    let identity = discovered
        .server_info()
        .expect("discover result carries the server's identity in _meta");
    assert_eq!(identity.name, "charter");
}

async fn step_a_legacy_client_still_works_by_default(app: &TestApp, admin_jwt: &str) {
    step("a_legacy_client_still_works_by_default");

    let client = legacy_mcp_client(&app.base_url, admin_jwt).await;

    let name = format!("legacy_widgets_{}", Uuid::new_v4().simple());
    let structured = call_tool(
        &client,
        "create_resource",
        json!({ "name": name, "description": "Created over the legacy handshake" }),
    )
    .await;
    assert_eq!(structured["name"].as_str(), Some(name.as_str()));

    drop(client.cancel().await);
}

async fn step_create_resource_persists_a_resources_row(
    app: &TestApp,
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("create_resource_persists_a_resources_row");

    let name = format!("widgets_{}", Uuid::new_v4().simple());
    let structured = call_tool(
        client,
        "create_resource",
        json!({ "name": name, "description": "Widget catalog" }),
    )
    .await;
    assert_eq!(structured["name"].as_str(), Some(name.as_str()));
    assert_eq!(structured["enabled"].as_bool(), Some(true));

    // The tool's own response is not the source of truth — check the row landed.
    let found = Resources::new(app.db())
        .find(&name)
        .await
        .expect("find resource")
        .expect("resource row exists after create_resource");
    assert_eq!(found.resource.name, name);
    assert_eq!(
        found.resource.description.as_deref(),
        Some("Widget catalog")
    );
}

async fn step_grant_permission_lets_a_previously_denied_caller_succeed(
    app: &TestApp,
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("grant_permission_lets_a_previously_denied_caller_succeed");

    let resource_name = format!("gadgets_{}", Uuid::new_v4().simple());
    seed_resource(app, &resource_name).await;
    let token = seed_user_with_role(app, "member").await;

    let http = reqwest::Client::new();
    let before = http
        .get(app.url(&format!("/v1/{resource_name}")))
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
        client,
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
        .get(app.url(&format!("/v1/{resource_name}")))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("after request");
    assert_eq!(
        after.status(),
        200,
        "the same caller should now succeed after grant_permission"
    );
}

/// The quickstart path: an API built only from MCP tool calls must actually
/// serve traffic. `create_resource` used to write the `resources` row and
/// nothing else, leaving no physical data table, so the first read of a
/// freshly agent-built resource came back 500 ("failed to list records") —
/// every field and permission correct, and still broken. Provisioning now
/// happens inside `kernel::db::Resources::create`, so no front door can skip it.
async fn step_a_resource_built_only_over_mcp_serves_traffic(
    app: &TestApp,
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("a_resource_built_only_over_mcp_serves_traffic");

    let resource_name = format!("tasks_{}", Uuid::new_v4().simple());

    // Nothing outside MCP touches the database in this step — no
    // `seed_resource`, no `Manager`, no CLI, no config import.
    call_tool(
        client,
        "create_resource",
        json!({
            "name": resource_name,
            "description": "Built entirely over MCP",
            "allow_anonymous_access": true,
        }),
    )
    .await;
    call_tool(
        client,
        "create_field",
        json!({
            "resource": resource_name,
            "name": "title",
            "type": "string",
            "required": true,
        }),
    )
    .await;
    call_tool(
        client,
        "attach_field",
        json!({
            "resource": resource_name,
            "field": "title",
            "required": true,
        }),
    )
    .await;
    call_tool(
        client,
        "grant_permission",
        json!({
            "resource": resource_name,
            "role": "anonymous",
            "action": "read",
            "fields": ["title"],
        }),
    )
    .await;

    // Unauthenticated, the way the quickstart's closing `curl` is.
    let response = reqwest::Client::new()
        .get(app.url(&format!("/v1/{resource_name}")))
        .send()
        .await
        .expect("anonymous read request completes");
    let status = response.status();
    let body = response.text().await.expect("response body");
    assert_eq!(
        status, 200,
        "an MCP-built resource must be readable, got {status}: {body}"
    );

    let doc: Value = serde_json::from_str(&body).expect("response is JSON");
    assert_eq!(
        doc.get("data").and_then(Value::as_array).map(Vec::len),
        Some(0),
        "a brand new resource lists no records: {doc}"
    );
}

/// Regression guard for launch finding A1: the tool's description promised
/// "does not touch the resource's records", while `kernel::db::Resources::delete` runs a
/// `DROP TABLE` — so an agent reading the description would wipe a table
/// believing it was unexposing one. The gate is now a required `confirm`, and an
/// unconfirmed call must leave the physical table and its rows exactly where
/// they were.
async fn step_delete_resource_without_confirm_is_rejected_and_the_table_survives(
    app: &TestApp,
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("delete_resource_without_confirm_is_rejected_and_the_table_survives");

    let resource_name = format!("keepme_{}", Uuid::new_v4().simple());
    seed_resource(app, &resource_name).await;
    app.db()
        .insert(&resource_name, &json!({ "name": "Ada Lovelace" }))
        .await
        .expect("seed a row to be destroyed if the gate fails");

    // Omitted entirely: `confirm` carries no serde default, so this is rejected
    // as a schema violation without ever reaching the tool body.
    let omitted = call_tool_expect_refusal(
        client,
        "delete_resource",
        json!({ "resource": resource_name }),
    )
    .await;
    assert!(
        omitted.contains("confirm"),
        "omitting confirm must be refused by name, got {omitted}"
    );

    // Explicitly declined: reaches the body and is refused there instead.
    let declined = call_tool_expect_refusal(
        client,
        "delete_resource",
        json!({ "resource": resource_name, "confirm": false }),
    )
    .await;
    assert!(
        declined.contains("confirm"),
        "confirm: false must be refused by name, got {declined}"
    );

    assert!(
        physical_table_exists(app, &resource_name).await,
        "an unconfirmed delete_resource must not drop {resource_name:?}"
    );
    let rows = app
        .db()
        .list(&resource_name, &kernel::db::DbListQuery::default())
        .await
        .expect("the surviving table is still queryable");
    assert_eq!(
        rows.len(),
        1,
        "the seeded row must survive an unconfirmed delete_resource"
    );
}

async fn step_delete_resource_with_confirm_drops_the_table(
    app: &TestApp,
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("delete_resource_with_confirm_drops_the_table");

    let resource_name = format!("dropme_{}", Uuid::new_v4().simple());
    seed_resource(app, &resource_name).await;
    app.db()
        .insert(&resource_name, &json!({ "name": "Ada Lovelace" }))
        .await
        .expect("seed a row");
    assert!(
        physical_table_exists(app, &resource_name).await,
        "the table must exist before the confirmed delete"
    );

    let structured = call_tool(
        client,
        "delete_resource",
        json!({ "resource": resource_name, "confirm": true }),
    )
    .await;
    assert_eq!(structured["deleted"].as_bool(), Some(true));

    assert!(
        !physical_table_exists(app, &resource_name).await,
        "a confirmed delete_resource drops the data table, rows and all"
    );
}

/// The gate has to be visible in `tools/list`, not just enforced on call: an
/// agent plans from the advertised schema, so `confirm` being absent from
/// `required` would leave it planning an unconfirmed call.
async fn step_the_delete_resource_tool_schema_requires_confirm(
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("the_delete_resource_tool_schema_requires_confirm");

    let tools = client.list_all_tools().await.expect("tools/list succeeds");
    let tool = tools
        .iter()
        .find(|tool| tool.name == "delete_resource")
        .expect("delete_resource is advertised");

    let required: Vec<&str> = tool
        .input_schema
        .get("required")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(
        required.contains(&"confirm"),
        "delete_resource's advertised schema must require confirm, got {required:?}"
    );

    let description = tool
        .description
        .as_deref()
        .expect("delete_resource carries a description");
    assert!(
        description.contains("drop") && description.contains("record"),
        "the description must say the data table and its records go: {description}"
    );
}

/// Regression guard for audit finding H4: `get_record`/`list_records` used to
/// read straight through the `kernel::db::Database` port with no permission lookup,
/// field projection, or row filter at all — any admin-gated MCP caller could
/// read every field of every row of any enabled resource. Now they act as the
/// role set by `CHARTER_MCP_ROLE`, and this harness's router wiring
/// (`TestApp` → `server::mcp_router_with`) doesn't configure one, so
/// both tools must refuse — even though the resource exists, is enabled, and
/// has a real seeded row sitting right there.
async fn step_list_records_and_get_record_refuse_without_a_configured_role(
    app: &TestApp,
    client: &RunningService<RoleClient, ClientInfo>,
) {
    step("list_records_and_get_record_refuse_without_a_configured_role");

    let resource_name = format!("contacts_{}", Uuid::new_v4().simple());
    seed_resource(app, &resource_name).await;
    let seeded = app
        .db()
        .insert(&resource_name, &json!({ "name": "Ada Lovelace" }))
        .await
        .expect("seed a row directly through the db port");

    call_tool_expect_error(client, "list_records", json!({ "table": resource_name })).await;
    call_tool_expect_error(
        client,
        "get_record",
        json!({ "table": resource_name, "id": seeded.id }),
    )
    .await;
}

/// The other half of H4: with a role configured, the read tools must apply
/// that role's permission the way `/v1/{resource}` does — project to its
/// `fields` and honour its row `filters` — rather than returning whole rows.
///
/// A separate app because the acting role is fixed at mount time.
#[tokio::test]
async fn mcp_read_tools_enforce_the_configured_role_permission() {
    let app = TestApp::spawn_opts(SpawnOptions {
        mcp_role: Some("user".to_owned()),
        ..SpawnOptions::default()
    })
    .await;

    let admin_jwt = app.admin_token(&unique_email("mcp-role-admin")).await;
    let client = mcp_client(&app.base_url, &admin_jwt).await;

    // A resource the `user` role has no read permission on at all.
    let ungranted = format!("ungranted_{}", Uuid::new_v4().simple());
    let seeded = {
        seed_resource(&app, &ungranted).await;
        app.db()
            .insert(&ungranted, &json!({ "name": "Ada Lovelace" }))
            .await
            .expect("seed a row")
    };
    step("read_tools_refuse_a_resource_the_role_cannot_read");
    call_tool_expect_error(&client, "list_records", json!({ "table": ungranted })).await;
    call_tool_expect_error(
        &client,
        "get_record",
        json!({ "table": ungranted, "id": seeded.id }),
    )
    .await;

    // A resource whose `user` read permission is filtered to rows owned by the
    // acting user. MCP has no principal, so `claim: id` can't resolve and the
    // filter must exclude everything rather than degrading to unfiltered.
    step("read_tools_fail_closed_on_a_claim_based_row_filter");
    let owned = format!("owned_{}", Uuid::new_v4().simple());
    let owner_id = Uuid::new_v4();
    let owned_row = app
        .register_owner_scoped_resource(&owned, "user", "id", owner_id)
        .await;

    let listed = call_tool(&client, "list_records", json!({ "table": owned })).await;
    assert_eq!(
        listed["returned"].as_u64(),
        Some(0),
        "a claim the caller can't satisfy must match no rows, got {listed}"
    );
    let fetched = call_tool(
        &client,
        "get_record",
        json!({ "table": owned, "id": owned_row }),
    )
    .await;
    assert_eq!(
        fetched["found"].as_bool(),
        Some(false),
        "a filtered-out row must read as absent, not 403, got {fetched}"
    );

    // The positive path: a readable resource comes back, projected down to the
    // permission's `fields` — a field the role wasn't granted must not appear.
    step("read_tools_project_a_readable_row_to_the_permitted_fields");
    let projected = format!("projected_{}", Uuid::new_v4().simple());
    let resource_id = seed_resource(&app, &projected).await;
    let db = app.db();
    let secret = Fields::new(Arc::clone(&db))
        .create(CreateField {
            name: "secret".to_owned(),
            field_type: "string".to_owned(),
            ..Default::default()
        })
        .await
        .expect("create secret field");
    ResourceFields::new(Arc::clone(&db))
        .attach(AttachField {
            resource_id,
            field_id: secret.id,
            ..Default::default()
        })
        .await
        .expect("attach secret field");
    kernel::db::Permissions::new(Arc::clone(&db))
        .create(kernel::db::CreatePermission {
            resource_id,
            role: "user".to_owned(),
            action: "read".to_owned(),
            fields: json!(["name"]),
            filters: None,
            checks: None,
        })
        .await
        .expect("grant user read on name only");
    let row = db
        .insert(
            &projected,
            &json!({ "name": "Ada Lovelace", "secret": "classified" }),
        )
        .await
        .expect("seed a row");

    let listed = call_tool(&client, "list_records", json!({ "table": projected })).await;
    assert_eq!(
        listed["returned"].as_u64(),
        Some(1),
        "an unfiltered readable resource must return its row, got {listed}"
    );
    let data = &listed["records"][0]["data"];
    assert_eq!(data["name"].as_str(), Some("Ada Lovelace"), "got {listed}");
    assert!(
        data.get("secret").is_none(),
        "a field outside the permission must be projected away, got {listed}"
    );

    let fetched = call_tool(
        &client,
        "get_record",
        json!({ "table": projected, "id": row.id }),
    )
    .await;
    assert_eq!(fetched["found"].as_bool(), Some(true), "got {fetched}");
    assert!(
        fetched["record"]["data"].get("secret").is_none(),
        "get_record must project the same way list_records does, got {fetched}"
    );

    // A filter on a hidden field must be `invalid_params`, not a 0-row vs
    // N-row oracle (`secret eq classified` vs `secret eq wrong`).
    step("list_records_rejects_a_filter_on_a_hidden_field");
    let listed_visible = call_tool(
        &client,
        "list_records",
        json!({
            "table": projected,
            "filters": [{ "field": "name", "op": "eq", "value": "Ada Lovelace" }],
        }),
    )
    .await;
    assert_eq!(
        listed_visible["returned"].as_u64(),
        Some(1),
        "a filter on a permitted field must still match, got {listed_visible}"
    );
    let result = client
        .call_tool(
            CallToolRequestParams::new("list_records").with_arguments(args(json!({
                "table": projected,
                "filters": [{ "field": "secret", "op": "eq", "value": "classified" }],
            }))),
        )
        .await;
    assert!(
        result.is_err(),
        "filtering a hidden field must be invalid_params, not a 0/N-row oracle, got: {result:?}"
    );

    drop(client.cancel().await);
}

#[tokio::test]
async fn mcp_tool_surface() {
    let app = TestApp::spawn().await;

    step_mcp_endpoint_rejects_an_unauthenticated_request(&app).await;

    let admin_jwt = app.admin_token(&unique_email("mcp-admin")).await;
    let client = mcp_client(&app.base_url, &admin_jwt).await;

    step_discover_advertises_2026_07_28_and_the_charter_identity(&client).await;
    step_a_legacy_client_still_works_by_default(&app, &admin_jwt).await;
    step_create_resource_persists_a_resources_row(&app, &client).await;
    step_grant_permission_lets_a_previously_denied_caller_succeed(&app, &client).await;
    step_a_resource_built_only_over_mcp_serves_traffic(&app, &client).await;
    step_the_delete_resource_tool_schema_requires_confirm(&client).await;
    step_delete_resource_without_confirm_is_rejected_and_the_table_survives(&app, &client).await;
    step_delete_resource_with_confirm_drops_the_table(&app, &client).await;
    step_list_records_and_get_record_refuse_without_a_configured_role(&app, &client).await;

    drop(client.cancel().await);
}

/// Strict mode's `initialize` still returns `Ok` — `negotiate_protocol_version` falls
/// back gracefully to the server's default rather than erroring on the handshake
/// itself — but `to_http()` also turns off legacy session mode, so the connection
/// never gets a session id and the legacy client's follow-up tool call has nowhere
/// to land. That's where strict mode actually bites, so that's what this asserts.
#[tokio::test]
async fn strict_mode_rejects_a_legacy_client() {
    let app = TestApp::spawn_opts(SpawnOptions {
        mcp_strict: true,
        ..Default::default()
    })
    .await;
    let admin_jwt = app.admin_token(&unique_email("mcp-admin")).await;
    let client = legacy_mcp_client(&app.base_url, &admin_jwt).await;

    let name = format!("strict_widgets_{}", Uuid::new_v4().simple());
    let result = client
        .call_tool(
            CallToolRequestParams::new("create_resource").with_arguments(args(json!({
                "name": name,
                "description": "should never persist",
            }))),
        )
        .await;

    assert!(
        result.is_err(),
        "a legacy session's follow-up tool call should be rejected once the server is \
         narrowed to 2026-07-28 only, got: {result:?}"
    );

    drop(client.cancel().await);
}
