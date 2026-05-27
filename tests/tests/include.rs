//! Integration tests for JSON:API `?include=` sideloading on
//! `/v1/{resource}` GET endpoints. Written TDD-first against
//! `examples/homes.yaml`; every test starts RED on the current binary
//! (`include` is not in the `list_query` dispatch table) and turns GREEN
//! incrementally as Steps 2–6 of the plan land.
//!
//! Scope under test:
//!   - many-to-one relations only (the only cardinality in the example
//!     registry)
//!   - nested includes via dotted paths (`?include=property_id.listed_by`)
//!   - strict permission enforcement: a 400 `INVALID_INCLUDE` when the
//!     caller can't read an included target type
//!   - dedupe, FK-null, soft-deleted target, empty parent set,
//!     self-referential cycle, permission row-filters
//!
//! Each test does its own `TestApp::spawn()` + `import_registry()` so they
//! run in parallel without coordination.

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

use db::{
    CreateField, CreatePermission, Fields, Permissions, PermissionsFilter, Resources,
    UpdatePermission,
};
use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use sqlx::Executor;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Fixtures + helpers (mirrors homes_registry.rs style)
// ---------------------------------------------------------------------------

struct Roles {
    user: reqwest::Client,
    user_id: Uuid,
    agent: reqwest::Client,
    agent_id: Uuid,
}

fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

fn cookie_client() -> reqwest::Client {
    reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("build reqwest client")
}

async fn setup() -> (TestApp, Roles) {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;

    let user_email = format!("user-{}@example.test", Uuid::new_v4());
    let user_client = cookie_client();
    let user_id = app
        .signup(
            &user_client,
            "Regular User",
            &user_email,
            "correct-horse-battery-staple",
        )
        .await;

    let agent_email = format!("agent-{}@example.test", Uuid::new_v4());
    let agent_client = cookie_client();
    let agent_id = app
        .signup(
            &agent_client,
            "Agent Smith",
            &agent_email,
            "correct-horse-battery-staple",
        )
        .await;
    app.set_role(agent_id, "agent").await;

    // The registry `users` resource maps to a separate data table (`_users`)
    // distinct from auth's `users` table. Nothing in the binary mirrors
    // signups into the registry yet, so we do it inline here — without it,
    // `?include=listed_by` would resolve to an empty target table.
    mirror_user_to_registry(&app, user_id, "Regular User", &user_email, "user").await;
    mirror_user_to_registry(&app, agent_id, "Agent Smith", &agent_email, "agent").await;

    let roles = Roles {
        user: user_client,
        user_id,
        agent: agent_client,
        agent_id,
    };
    (app, roles)
}

async fn mirror_user_to_registry(
    app: &TestApp,
    id: Uuid,
    name: &str,
    email: &str,
    primary_role: &str,
) {
    let data = json!({
        "name": name,
        "email": email,
        "image": null,
        "primary_role": primary_role,
    });
    sqlx::query(r#"INSERT INTO "_users" (id, data) VALUES ($1, $2) ON CONFLICT (id) DO UPDATE SET data = EXCLUDED.data"#)
        .bind(id)
        .bind(&data)
        .execute(&app.pool)
        .await
        .expect("mirror user into registry");
}

/// Default attribute bag for a property listed by `roles.agent`. Tests pass
/// `overrides` for varied seeding.
async fn create_property_with(app: &TestApp, roles: &Roles, overrides: Value) -> Uuid {
    let mut attributes = json!({
        "title": "Sunny 3BR",
        "price": 750_000,
        "bedrooms": 3,
        "bathrooms": 2,
        "property_type": "house",
        "status": "active",
        "address": "123 Main St",
        "city": "Austin",
        "state": "TX",
        "zip_code": "78701",
        "listed_by": roles.agent_id.to_string(),
    });
    if let (Value::Object(base), Value::Object(over)) = (&mut attributes, &overrides) {
        for (k, v) in over {
            base.insert(k.clone(), v.clone());
        }
    }
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": { "type": "properties", "attributes": attributes } }))
        .send()
        .await
        .expect("agent create property");
    assert_eq!(
        response.status(),
        201,
        "agent should be able to create properties"
    );
    let body: Value = response.json().await.expect("create-property json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("response carries property id")
}

async fn create_favorite(app: &TestApp, roles: &Roles, property_id: Uuid) -> Uuid {
    let response = roles
        .user
        .post(app.url("/v1/favorites"))
        .json(&json!({
            "data": {
                "type": "favorites",
                "attributes": {
                    "property_id": property_id.to_string(),
                    "user_id": roles.user_id.to_string(),
                }
            }
        }))
        .send()
        .await
        .expect("user create favorite");
    assert_eq!(response.status(), 201, "user should be able to favorite");
    let body: Value = response.json().await.expect("create-favorite json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("response carries favorite id")
}

async fn resource_id(app: &TestApp, name: &str) -> Uuid {
    Resources::new(app.pool.clone())
        .find(name)
        .await
        .expect("find resource")
        .expect("resource exists")
        .resource
        .id
}

async fn add_permission(
    app: &TestApp,
    resource: &str,
    role: &str,
    action: &str,
    fields: Value,
    filters: Option<Value>,
) {
    let rid = resource_id(app, resource).await;
    Permissions::new(app.pool.clone())
        .create(CreatePermission {
            resource_id: rid,
            role: role.to_owned(),
            action: action.to_owned(),
            fields,
            filters,
            checks: None,
        })
        .await
        .expect("create permission");
}

async fn override_users_user_read_filter(app: &TestApp, filter: Value) {
    let rid = resource_id(app, "users").await;
    let perms = Permissions::new(app.pool.clone())
        .list(PermissionsFilter {
            resource_id: Some(rid),
            role: Some("user".to_owned()),
        })
        .await
        .expect("list user perms");
    let perm = perms
        .into_iter()
        .find(|p| p.action == "read")
        .expect("user.users.read exists from yaml");
    Permissions::new(app.pool.clone())
        .update(
            perm.id,
            UpdatePermission {
                filters: Some(Some(filter)),
                ..Default::default()
            },
        )
        .await
        .expect("update perm")
        .expect("row exists");
}

async fn add_relation_field(
    app: &TestApp,
    resource: &str,
    name: &str,
    target_resource: &str,
    target_field: &str,
) {
    let rid = resource_id(app, resource).await;
    Fields::new(app.pool.clone())
        .create(CreateField {
            resource_id: rid,
            name: name.to_owned(),
            field_type: "relation".to_owned(),
            relations: Some(json!({
                "resource": target_resource,
                "field": target_field,
                "type": "many-to-one",
            })),
            ..Default::default()
        })
        .await
        .expect("create relation field");
}

/// Append a field name to a `permission.fields` array (which is a JSON
/// array). Used when a new relation field must be made readable to a role
/// for the include path to resolve.
async fn grant_field_read(app: &TestApp, role: &str, resource: &str, new_field: &str) {
    let rid = resource_id(app, resource).await;
    let perms = Permissions::new(app.pool.clone())
        .list(PermissionsFilter {
            resource_id: Some(rid),
            role: Some(role.to_owned()),
        })
        .await
        .expect("list perms");
    let perm = perms
        .into_iter()
        .find(|p| p.action == "read")
        .expect("read perm exists");
    let mut arr = perm.fields.as_array().cloned().unwrap_or_default();
    arr.push(Value::String(new_field.to_owned()));
    Permissions::new(app.pool.clone())
        .update(
            perm.id,
            UpdatePermission {
                fields: Some(Value::Array(arr)),
                ..Default::default()
            },
        )
        .await
        .expect("update perm")
        .expect("row exists");
}

/// Directly insert a property bypassing the API. Used when a test needs a
/// row that wouldn't pass the create handler's validation/checks (e.g.
/// `listed_by` = null, which the agent.create check forbids).
async fn insert_property_raw(app: &TestApp, data: Value) -> Uuid {
    let row: (Uuid,) =
        sqlx::query_as(r#"INSERT INTO "_properties" (data) VALUES ($1) RETURNING id"#)
            .bind(&data)
            .fetch_one(&app.pool)
            .await
            .expect("raw insert property");
    row.0
}

/// Soft-delete a registry `users` row. The registry `users` resource is a
/// separate data table (`_users`) from auth's `users` table.
async fn soft_delete_registry_user(app: &TestApp, id: Uuid) {
    app.pool
        .execute(
            sqlx::query(r#"UPDATE "_users" SET deleted_at = now() WHERE id = $1"#).bind(id),
        )
        .await
        .expect("soft-delete registry user");
}

fn collect_included_ids<'a>(body: &'a Value, type_name: &str) -> Vec<&'a str> {
    body["included"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|v| v["type"] == json!(type_name))
                .filter_map(|v| v["id"].as_str())
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Test cases (Step 1 of the plan)
// ---------------------------------------------------------------------------

/// 1. Top-level many-to-one: `?include=listed_by` returns the user under
/// `included` and sets `relationships.listed_by.data` on each property.
#[tokio::test]
async fn include_top_level_many_to_one() {
    let (app, roles) = setup().await;
    let _ = create_property_with(&app, &roles, json!({})).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");

    let item = &body["data"][0];
    assert_eq!(
        item["relationships"]["listed_by"]["data"]["type"],
        json!("users"),
        "linkage type set: {body}"
    );
    assert_eq!(
        item["relationships"]["listed_by"]["data"]["id"].as_str(),
        Some(roles.agent_id.to_string().as_str()),
        "linkage id set: {body}"
    );

    let users = collect_included_ids(&body, "users");
    assert!(
        users.contains(&roles.agent_id.to_string().as_str()),
        "user appears in included: {body}"
    );
}

/// 2. `show` endpoint accepts `?include=`.
#[tokio::test]
async fn include_works_on_show_endpoint() {
    let (app, roles) = setup().await;
    let id = create_property_with(&app, &roles, json!({})).await;

    let response = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}?include=listed_by")))
        .send()
        .await
        .expect("user show property");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");
    assert_eq!(
        body["data"]["relationships"]["listed_by"]["data"]["id"].as_str(),
        Some(roles.agent_id.to_string().as_str())
    );
    let users = collect_included_ids(&body, "users");
    assert_eq!(users.len(), 1, "single user in included: {body}");
}

/// 3. Nested: `?include=property_id.listed_by` on favorites returns both
/// the property AND the user who listed it.
#[tokio::test]
async fn include_nested_two_levels() {
    let (app, roles) = setup().await;
    let property_id = create_property_with(&app, &roles, json!({})).await;
    let _ = create_favorite(&app, &roles, property_id).await;

    let response = roles
        .user
        .get(app.url("/v1/favorites?include=property_id.listed_by"))
        .send()
        .await
        .expect("user list favorites");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");

    let favorite = &body["data"][0];
    assert_eq!(
        favorite["relationships"]["property_id"]["data"]["id"].as_str(),
        Some(property_id.to_string().as_str())
    );

    let props = collect_included_ids(&body, "properties");
    assert!(
        props.contains(&property_id.to_string().as_str()),
        "property in included: {body}"
    );
    let users = collect_included_ids(&body, "users");
    assert!(
        users.contains(&roles.agent_id.to_string().as_str()),
        "transitively-included user in included: {body}"
    );
}

/// 4. Two properties owned by the same agent → the agent appears once in
/// `included`.
#[tokio::test]
async fn include_dedupes_by_type_and_id() {
    let (app, roles) = setup().await;
    let _ = create_property_with(&app, &roles, json!({ "title": "First" })).await;
    let _ = create_property_with(&app, &roles, json!({ "title": "Second" })).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");

    let users = collect_included_ids(&body, "users");
    let agent = roles.agent_id.to_string();
    let count = users.iter().filter(|id| **id == agent.as_str()).count();
    assert_eq!(count, 1, "user appears exactly once: {body}");
}

/// 5. Duplicate paths in the include parameter merge into one tree. The
/// response is byte-equivalent to a single-mention `?include=listed_by`.
#[tokio::test]
async fn include_duplicate_paths_merge() {
    let (app, roles) = setup().await;
    let _ = create_property_with(&app, &roles, json!({})).await;

    let single = roles
        .user
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("single include");
    assert_eq!(single.status(), 200, "single include is happy");
    let single_body: Value = single.json().await.expect("json");

    let duped = roles
        .user
        .get(app.url("/v1/properties?include=listed_by,listed_by"))
        .send()
        .await
        .expect("duped include");
    assert_eq!(duped.status(), 200, "duped include is happy");
    let duped_body: Value = duped.json().await.expect("json");

    assert_eq!(
        single_body, duped_body,
        "duped path collapses to same response"
    );
}

/// 6. FK is null on the parent → linkage is `{ "data": null }`, the user
/// is not in `included`.
#[tokio::test]
async fn include_fk_null_emits_null_linkage() {
    let (app, roles) = setup().await;
    // The agent.create check requires listed_by == claim:id, so we bypass
    // the create handler to put a row with a null FK on the table.
    let id = insert_property_raw(
        &app,
        json!({
            "title": "Mystery Listing",
            "price": 100,
            "bedrooms": 1,
            "bathrooms": 1,
            "property_type": "house",
            "status": "active",
            "address": "1 Anywhere Ln",
            "city": "Austin",
            "state": "TX",
            "zip_code": "78702",
            "listed_by": null,
        }),
    )
    .await;

    let response = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}?include=listed_by")))
        .send()
        .await
        .expect("show");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");

    assert!(
        body["data"]["relationships"].is_object(),
        "relationships block is emitted: {body}"
    );
    assert_eq!(
        body["data"]["relationships"]["listed_by"]["data"],
        Value::Null,
        "linkage data is null: {body}"
    );
    assert!(
        body["included"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "included omitted or empty: {body}"
    );
}

/// 7. FK points at a soft-deleted target → linkage is `{ "data": null }`
/// (the loader filters `deleted_at IS NULL`) and the target is absent from
/// `included`. We accept "linkage is null" as the documented behavior;
/// emitting a populated linkage with no `included` entry would mislead the
/// client into thinking the row exists.
#[tokio::test]
async fn include_fk_soft_deleted_target() {
    let (app, roles) = setup().await;
    let id = create_property_with(&app, &roles, json!({})).await;
    soft_delete_registry_user(&app, roles.agent_id).await;

    let response = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}?include=listed_by")))
        .send()
        .await
        .expect("show");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");

    assert!(
        body["data"]["relationships"].is_object(),
        "relationships block is emitted: {body}"
    );
    assert_eq!(
        body["data"]["relationships"]["listed_by"]["data"],
        Value::Null,
        "soft-deleted user → null linkage: {body}"
    );
    let users = collect_included_ids(&body, "users");
    assert!(users.is_empty(), "no user in included: {body}");
}

/// 8. Self-referential relation (`users.manager_id → users`). With depth=2
/// the resolver follows the chain twice but the dedupe set prevents
/// infinite recursion, and each user appears once in `included`.
#[tokio::test]
async fn include_self_referential_cycle_terminates() {
    let (app, roles) = setup().await;
    // Add a manager_id relation on users and make it readable to user role.
    add_relation_field(&app, "users", "manager_id", "users", "id").await;
    grant_field_read(&app, "user", "users", "manager_id").await;
    // Make the agent their own manager (creates a self-cycle).
    sqlx::query(r#"UPDATE "_users" SET data = data || jsonb_build_object('manager_id', $1::text) WHERE id = $1"#)
        .bind(roles.agent_id)
        .execute(&app.pool)
        .await
        .expect("set manager_id");

    let _ = create_property_with(&app, &roles, json!({})).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=listed_by.manager_id"))
        .send()
        .await
        .expect("nested");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");

    let users = collect_included_ids(&body, "users");
    let agent = roles.agent_id.to_string();
    let count = users.iter().filter(|id| **id == agent.as_str()).count();
    assert_eq!(count, 1, "self-cycle dedupes to one entry: {body}");
}

/// 9. Index returns zero records → `included` is absent or empty, no
/// fetches issued.
#[tokio::test]
async fn include_with_empty_parent_set() {
    let (app, roles) = setup().await;
    // No properties created → list returns [].

    let response = roles
        .user
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("list");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(body["data"], json!([]), "empty parent: {body}");
    assert!(
        body["included"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "no included for empty parent: {body}"
    );
}

/// 10. Permission row-filters on the target type are applied to the
/// include fetch — a user excluded by the filter is absent from `included`
/// and the parent's linkage is `null`.
#[tokio::test]
async fn include_respects_permission_row_filters() {
    let (app, roles) = setup().await;
    // Override the user.users.read permission with a filter that excludes
    // every existing row (no mirrored user has primary_role = "nobody").
    override_users_user_read_filter(
        &app,
        json!([{
            "field": "primary_role",
            "operator": "eq",
            "value": "nobody"
        }]),
    )
    .await;
    let id = create_property_with(&app, &roles, json!({})).await;

    let response = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}?include=listed_by")))
        .send()
        .await
        .expect("show");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");

    assert!(
        body["data"]["relationships"].is_object(),
        "relationships block is emitted: {body}"
    );
    assert_eq!(
        body["data"]["relationships"]["listed_by"]["data"],
        Value::Null,
        "row-filter excludes target → null linkage: {body}"
    );
    let users = collect_included_ids(&body, "users");
    assert!(
        users.is_empty(),
        "filtered-out user not in included: {body}"
    );
}

/// 11. Strict permission: a role with no read on the target resource
/// cannot include from it. Returns 400 `INVALID_INCLUDE`, NOT 403 — the
/// request itself is legal; the include subtree isn't.
#[tokio::test]
async fn include_target_unreadable_returns_400() {
    let (app, _roles) = setup().await;

    // Create a "limited" role with read access to properties (including the
    // listed_by FK field) but no permission on users. Then sign up a user
    // with that role and try to include listed_by.
    add_permission(
        &app,
        "properties",
        "limited",
        "read",
        json!([
            "title", "price", "listed_by"
        ]),
        None,
    )
    .await;
    let limited_client = cookie_client();
    let limited_id = app
        .signup(
            &limited_client,
            "Limited User",
            &format!("limited-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;
    app.set_role(limited_id, "limited").await;

    let response = limited_client
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("limited list");
    assert_eq!(response.status(), 400, "unreadable target → 400");
    let body: Value = response.json().await.expect("error json");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_INCLUDE"));
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("include")
    );
}

/// 12. Unknown include name (not a field at all) → 400 `INVALID_INCLUDE`.
#[tokio::test]
async fn include_unknown_name_returns_400() {
    let (app, roles) = setup().await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=nonexistent"))
        .send()
        .await
        .expect("list");
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.expect("error json");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_INCLUDE"));
}

/// 13. Include name points at an existing scalar field (not a relation)
/// → 400.
#[tokio::test]
async fn include_non_relation_field_returns_400() {
    let (app, roles) = setup().await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=title"))
        .send()
        .await
        .expect("list");
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.expect("error json");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_INCLUDE"));
}

/// 14. Include name points at a relation field that exists on the parent
/// resource but is NOT in the caller's allowed read fields. The parser
/// rejects before resolution.
#[tokio::test]
async fn include_relation_not_in_allowed_fields_returns_400() {
    let (app, _roles) = setup().await;

    // Give "limited" role read on properties WITHOUT listed_by in fields.
    add_permission(
        &app,
        "properties",
        "limited",
        "read",
        json!(["title", "price"]),
        None,
    )
    .await;
    let limited_client = cookie_client();
    let limited_id = app
        .signup(
            &limited_client,
            "Limited User",
            &format!("limited-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;
    app.set_role(limited_id, "limited").await;

    let response = limited_client
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("list");
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.expect("error json");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_INCLUDE"));
}

/// 15. Depth cap (v1 hardcoded at 3) — `?include=a.b.c.d` (4 segments)
/// → 400 `INVALID_INCLUDE`.
#[tokio::test]
async fn include_depth_cap_returns_400() {
    let (app, roles) = setup().await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=a.b.c.d"))
        .send()
        .await
        .expect("list");
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.expect("error json");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("INVALID_INCLUDE"));
}

/// 16. Combined with `?fields=` sparse fieldset: the parent attributes get
/// projected to `title` only, but the included user keeps its own
/// role-allowed fields (sparse fieldsets on includes are v2).
#[tokio::test]
async fn include_with_sparse_fieldset_on_parent() {
    let (app, roles) = setup().await;
    let _ = create_property_with(&app, &roles, json!({})).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?include=listed_by&fields=title"))
        .send()
        .await
        .expect("list");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");

    let attrs = body["data"][0]["attributes"]
        .as_object()
        .expect("attributes is object");
    assert!(attrs.contains_key("title"), "title kept: {attrs:?}");
    assert!(!attrs.contains_key("price"), "price filtered: {attrs:?}");

    // Included user retains its role-allowed read fields (not narrowed by
    // the parent's `?fields=`).
    let included = body["included"]
        .as_array()
        .expect("included present")
        .iter()
        .find(|v| v["type"] == json!("users"))
        .expect("user in included");
    let user_attrs = included["attributes"]
        .as_object()
        .expect("user attributes object");
    // The `user` role's read on `users` is name/email/image/primary_role
    // (homes.yaml lines 279-287). At minimum `name` must be present.
    assert!(
        user_attrs.contains_key("name"),
        "included user retains name: {user_attrs:?}"
    );
}
