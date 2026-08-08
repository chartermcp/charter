//! Integration tests for JSON:API `?include=` sideloading on
//! `/v1/{resource}` GET endpoints, against `examples/homes.yaml`. Covers
//! many-to-one relations, nested dotted-path includes, permission
//! enforcement (400 `INVALID_INCLUDE`), dedupe, FK-null, soft-deleted
//! targets, empty parent sets, self-referential cycles, and row-filters.
//!
//! Chained into two scenarios that each share one Postgres testcontainer
//! across their steps (see `tests/src/lib.rs` for why): scenario A covers
//! everything that only *adds* data, and scenario B is split out because its
//! two steps perform terminal mutations (soft-deleting the agent's registry
//! row, then rewriting the shared `user -> users.read` filter to exclude
//! every registry user) that would permanently break scenario A's later
//! assertions if run in the same container.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use db::{CreateField, Fields, Permissions, PermissionsFilter, Resources, UpdatePermission};
use integration_tests::{TestApp, step, unique_email};
use serde_json::{Value, json};
use sqlx::Executor;
use uuid::Uuid;

struct Roles {
    user: reqwest::Client,
    user_id: Uuid,
    agent: reqwest::Client,
    agent_id: Uuid,
}

/// Sign up a `user`-role client and an `agent`-role client, and mirror both
/// into the registry's `_users` table so `?include=listed_by` has a target
/// row to resolve.
async fn setup_roles(app: &TestApp) -> Roles {
    let user_email = unique_email("user");
    let (user_client, user_id) = app
        .signup_with_role(
            "Regular User",
            &user_email,
            "correct-horse-battery-staple",
            None,
        )
        .await;

    let agent_email = unique_email("agent");
    let (agent_client, agent_id) = app
        .signup_with_role(
            "Agent Smith",
            &agent_email,
            "correct-horse-battery-staple",
            Some("agent"),
        )
        .await;

    // The registry `users` resource is a separate `_users` table from auth's
    // `users`, and signups aren't mirrored into it automatically — without
    // this, `?include=listed_by` would resolve to an empty target table.
    mirror_user_to_registry(app, user_id, "Regular User", &user_email, "user").await;
    mirror_user_to_registry(app, agent_id, "Agent Smith", &agent_email, "agent").await;

    Roles {
        user: user_client,
        user_id,
        agent: agent_client,
        agent_id,
    }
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

/// Default attribute bag for a property listed by `roles.agent`.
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

/// Look up a metadata `resources` row's id by name; several helpers below
/// need it to attach permissions/fields to an existing homes.yaml resource.
async fn resource_id(app: &TestApp, name: &str) -> Uuid {
    Resources::new(app.db())
        .find(name)
        .await
        .expect("find resource")
        .expect("resource exists")
        .resource
        .id
}

/// Create an ad-hoc permission row for a role that doesn't otherwise exist
/// in homes.yaml, used to exercise permission-boundary tests.
///
/// Goes through the admin metadata API rather than writing the row directly:
/// `resource_context` caches resolved resources by path segment, and only the
/// registry CRUD handlers call `ResourceCache::invalidate_all`. A direct store
/// write would be invisible to a chained scenario that already warmed the cache
/// for `resource`, leaving the 60s TTL as the only backstop.
async fn add_permission(
    app: &TestApp,
    admin: &reqwest::Client,
    resource: &str,
    role: &str,
    action: &str,
    fields: Value,
) {
    let rid = resource_id(app, resource).await;
    let response = admin
        .post(app.url("/v1/metadata/permissions"))
        .json(&json!({
            "resource_id": rid,
            "role": role,
            "action": action,
            "fields": fields,
        }))
        .send()
        .await
        .expect("create permission");
    assert_eq!(
        response.status(),
        201,
        "permission create should be 201: {:?}",
        response.text().await.ok()
    );
}

/// Replace the `user` role's `users.read` filter with a custom one, so a
/// test can control exactly which registry users are visible via include.
async fn override_users_user_read_filter(app: &TestApp, filter: Value) {
    let rid = resource_id(app, "users").await;
    let perms = Permissions::new(app.db())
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
    Permissions::new(app.db())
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

/// Add a many-to-one relation field to a resource at runtime (homes.yaml
/// doesn't define a self-referential `users.manager_id`).
async fn add_relation_field(
    app: &TestApp,
    resource: &str,
    name: &str,
    target_resource: &str,
    target_field: &str,
) {
    let rid = resource_id(app, resource).await;
    Fields::new(app.db())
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

/// Append a field name to a role's `permission.fields` array so a new
/// relation field is readable enough for the include path to resolve.
async fn grant_field_read(app: &TestApp, role: &str, resource: &str, new_field: &str) {
    let rid = resource_id(app, resource).await;
    let perms = Permissions::new(app.db())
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
    Permissions::new(app.db())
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

/// Insert a property bypassing the API, for rows that wouldn't pass the
/// create handler's checks (e.g. `listed_by = null`, forbidden for agents).
async fn insert_property_raw(app: &TestApp, data: Value) -> Uuid {
    let row: (Uuid,) =
        sqlx::query_as(r#"INSERT INTO "_properties" (data) VALUES ($1) RETURNING id"#)
            .bind(&data)
            .fetch_one(&app.pool)
            .await
            .expect("raw insert property");
    row.0
}

/// Soft-delete a registry `users` row (the `_users` table, not auth's `users`).
async fn soft_delete_registry_user(app: &TestApp, id: Uuid) {
    app.pool
        .execute(sqlx::query(r#"UPDATE "_users" SET deleted_at = now() WHERE id = $1"#).bind(id))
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

/// Additive-only steps: every step here only creates rows or grants
/// permissions, so ordering among them (besides the empty-parent-set check
/// running first) doesn't matter for correctness.
#[tokio::test]
async fn include_resolves_relations_across_shapes() {
    let app = TestApp::spawn_with_homes_registry().await;
    let roles = setup_roles(&app).await;

    // MUST run first: asserts behavior when zero properties exist, so any
    // later step that creates a property would break it.
    step_include_with_empty_parent_set(&app, &roles).await;
    step_include_top_level_many_to_one(&app, &roles).await;
    step_include_works_on_show_endpoint(&app, &roles).await;
    step_include_nested_two_levels(&app, &roles).await;
    step_include_dedupes_by_type_and_id(&app, &roles).await;
    step_include_duplicate_paths_merge(&app, &roles).await;
    step_include_fk_null_emits_null_linkage(&app, &roles).await;
    step_include_self_referential_cycle_terminates(&app, &roles).await;
    step_include_with_sparse_fieldset_on_parent(&app, &roles).await;

    // Granting the `limited` role goes through the admin metadata API so the
    // resource cache — warmed by every step above — is invalidated.
    let (admin, _admin_id) = app
        .signup_with_role(
            "Registry Admin",
            &unique_email("admin"),
            "correct-horse-battery-staple",
            Some("admin"),
        )
        .await;
    step_include_target_unreadable_returns_400(&app, &admin).await;
}

/// Split out from `include_resolves_relations_across_shapes`: both steps
/// perform terminal mutations that permanently break every assertion in
/// that scenario. `soft_delete_registry_user` soft-deletes the agent's
/// `_users` row, and `override_users_user_read_filter` rewrites the shared
/// `user -> users.read` permission filter to exclude every registry user.
/// After either runs, `include=listed_by` returns nothing for the `user`
/// role forever in that container.
#[tokio::test]
async fn include_target_becomes_unreadable() {
    let app = TestApp::spawn_with_homes_registry().await;
    let roles = setup_roles(&app).await;

    step_include_fk_soft_deleted_target(&app, &roles).await;
    step_include_respects_permission_row_filters(&app, &roles).await;
}

/// Sets `relationships.listed_by.data` linkage and adds the user to `included`.
async fn step_include_top_level_many_to_one(app: &TestApp, roles: &Roles) {
    step("include_top_level_many_to_one");
    let _ = create_property_with(app, roles, json!({})).await;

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

async fn step_include_works_on_show_endpoint(app: &TestApp, roles: &Roles) {
    step("include_works_on_show_endpoint");
    let id = create_property_with(app, roles, json!({})).await;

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

/// Nested include resolves both hops: the property and its `listed_by` user.
async fn step_include_nested_two_levels(app: &TestApp, roles: &Roles) {
    step("include_nested_two_levels");
    let property_id = create_property_with(app, roles, json!({})).await;
    let _ = create_favorite(app, roles, property_id).await;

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

/// Same agent listed twice — the included user set must still dedupe to one entry.
async fn step_include_dedupes_by_type_and_id(app: &TestApp, roles: &Roles) {
    step("include_dedupes_by_type_and_id");
    let _ = create_property_with(app, roles, json!({ "title": "First" })).await;
    let _ = create_property_with(app, roles, json!({ "title": "Second" })).await;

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

/// Duplicate paths merge into one tree — response must equal a single mention.
async fn step_include_duplicate_paths_merge(app: &TestApp, roles: &Roles) {
    step("include_duplicate_paths_merge");
    let _ = create_property_with(app, roles, json!({})).await;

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

async fn step_include_fk_null_emits_null_linkage(app: &TestApp, roles: &Roles) {
    step("include_fk_null_emits_null_linkage");
    // agent.create requires listed_by == claim:id, so bypass the create
    // handler to put a row with a null FK on the table.
    let id = insert_property_raw(
        app,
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
        body["included"].as_array().is_none_or(Vec::is_empty),
        "included omitted or empty: {body}"
    );
}

/// FK to a soft-deleted target → null linkage (loader filters `deleted_at
/// IS NULL`), not a populated linkage with a missing `included` entry,
/// which would mislead the client into thinking the row exists.
async fn step_include_fk_soft_deleted_target(app: &TestApp, roles: &Roles) {
    step("include_fk_soft_deleted_target");
    let id = create_property_with(app, roles, json!({})).await;
    soft_delete_registry_user(app, roles.agent_id).await;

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

/// Self-referential relation (`users.manager_id -> users`): the dedupe set
/// must prevent infinite recursion when a user is their own manager.
async fn step_include_self_referential_cycle_terminates(app: &TestApp, roles: &Roles) {
    step("include_self_referential_cycle_terminates");
    add_relation_field(app, "users", "manager_id", "users", "id").await;
    grant_field_read(app, "user", "users", "manager_id").await;
    // Make the agent their own manager (creates a self-cycle).
    sqlx::query(r#"UPDATE "_users" SET data = data || jsonb_build_object('manager_id', $1::text) WHERE id = $1"#)
        .bind(roles.agent_id)
        .execute(&app.pool)
        .await
        .expect("set manager_id");

    let _ = create_property_with(app, roles, json!({})).await;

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

async fn step_include_with_empty_parent_set(app: &TestApp, roles: &Roles) {
    step("include_with_empty_parent_set");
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
        body["included"].as_array().is_none_or(Vec::is_empty),
        "no included for empty parent: {body}"
    );
}

/// Permission row-filters on the target type apply to the include fetch too.
async fn step_include_respects_permission_row_filters(app: &TestApp, roles: &Roles) {
    step("include_respects_permission_row_filters");
    // Filter excludes every existing row (no mirrored user has primary_role = "nobody").
    override_users_user_read_filter(
        app,
        json!([{
            "field": "primary_role",
            "operator": "eq",
            "value": "nobody"
        }]),
    )
    .await;
    let id = create_property_with(app, roles, json!({})).await;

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

// Unknown include name, non-relation include target, a role-filtered-out
// field, and the depth cap are covered at the unit level in
// `http::include_query::tests` instead (`unknown_top_level_errors`,
// `non_relation_top_level_errors`, `depth_cap_errors`): an allowed-set miss
// and a truly-unknown name hit the same `allowed.get(top) == None` branch,
// so the integration-level equivalents were redundant and removed.

/// A role with no read on the target resource gets 400 `INVALID_INCLUDE`,
/// not 403 — the request itself is legal, only the include subtree isn't.
async fn step_include_target_unreadable_returns_400(app: &TestApp, admin: &reqwest::Client) {
    step("include_target_unreadable_returns_400");

    // "limited" role: read on properties (incl. listed_by FK) but not users.
    add_permission(
        app,
        admin,
        "properties",
        "limited",
        "read",
        json!(["title", "price", "listed_by"]),
    )
    .await;
    let (limited_client, _limited_id) = app
        .signup_with_role(
            "Limited User",
            &unique_email("limited"),
            "correct-horse-battery-staple",
            Some("limited"),
        )
        .await;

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

/// Parent attributes are projected by `?fields=`, but the included user
/// keeps its own role-allowed fields (sparse fieldsets on includes are v2).
async fn step_include_with_sparse_fieldset_on_parent(app: &TestApp, roles: &Roles) {
    step("include_with_sparse_fieldset_on_parent");
    let _ = create_property_with(app, roles, json!({})).await;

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

    let included = body["included"]
        .as_array()
        .expect("included present")
        .iter()
        .find(|v| v["type"] == json!("users"))
        .expect("user in included");
    let user_attrs = included["attributes"]
        .as_object()
        .expect("user attributes object");
    // `user` role's read on `users` includes name/email/image/primary_role.
    assert!(
        user_attrs.contains_key("name"),
        "included user retains name: {user_attrs:?}"
    );
}
