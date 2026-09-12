//! Proves the resource-metadata cache (`server::middleware::resource_cache`)
//! is invalidated by registry CRUD, so mutations are visible on the very next
//! `/v1/{resource}` request rather than only after the TTL expires.
//!
//! All five checks share one app/container: `resource_disable_...` disables
//! `properties` outright, and `resource_context` checks `enabled` before any
//! permission lookup, so once that step runs the resource 404s for every
//! role for the rest of the container's life. It therefore MUST run before
//! any other step that still needs `properties` — the final
//! `deleting_the_permission_...` step registers its own resource instead, so
//! it is unaffected and can safely run last.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use db::Manager;
use integration_tests::{TestApp, assert_json_api_error, step, unique_email};
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

/// Look up a `resources` row's id by name via the metadata API — the YAML
/// importer writes straight to the database, so the row's id isn't known to
/// the test until it asks for it this way.
async fn resource_id_by_name(app: &TestApp, admin: &reqwest::Client, name: &str) -> Uuid {
    let response = admin
        .get(app.url("/registry/resources"))
        .send()
        .await
        .expect("list resources");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["attributes"]["name"] == json!(name))
        .and_then(|row| row["id"].as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or_else(|| panic!("resource `{name}` should exist after import"))
}

/// A minimally valid `properties` attribute set, per `examples/homes.yaml`'s
/// required fields. `listed_by` must equal the creating agent's id — the
/// YAML's `create` permission on `properties` checks it against the caller's
/// claim.
fn base_property_attrs(agent_id: Uuid) -> Value {
    json!({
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
        "listed_by": agent_id.to_string(),
    })
}

async fn step_cache_hit_returns_consistent_data_across_repeated_requests(app: &TestApp) {
    step("cache_hit_returns_consistent_data_across_repeated_requests");

    let (agent, agent_id) = app
        .signup_with_role(
            "Agent Warm",
            &unique_email("agent"),
            PASSWORD,
            Some("agent"),
        )
        .await;
    let (reader, _reader_id) = app
        .signup_with_role("Reader", &unique_email("reader"), PASSWORD, None)
        .await;

    let create = agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": base_property_attrs(agent_id),
            }
        }))
        .send()
        .await
        .expect("create property");
    assert_eq!(create.status(), 201, "seed property should be created");

    // First GET is a cache miss (populates the entry), second is a hit.
    let first = reader
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("first get");
    assert_eq!(first.status(), 200);
    let first_body: Value = first.json().await.expect("first json");

    let second = reader
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("second get");
    assert_eq!(second.status(), 200);
    let second_body: Value = second.json().await.expect("second json");

    assert_eq!(
        first_body, second_body,
        "a warm cache hit must return the same data as the miss that warmed it"
    );
}

async fn step_permission_grant_takes_effect_immediately_not_after_ttl(
    app: &TestApp,
    admin: &reqwest::Client,
    resource_id: Uuid,
) {
    step("permission_grant_takes_effect_immediately_not_after_ttl");

    // `guest` is a fresh role with no permission on `properties` yet —
    // homes.yaml never mentions it.
    let (guest, _guest_id) = app
        .signup_with_role("Guest", &unique_email("guest"), PASSWORD, Some("guest"))
        .await;

    let before = guest
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("before get");
    assert_eq!(before.status(), 403, "guest has no read permission yet");

    let grant = admin
        .post(app.url("/registry/permissions"))
        .json(&json!({
            "resource_id": resource_id,
            "role": "guest",
            "action": "read",
            "fields": ["title"],
        }))
        .send()
        .await
        .expect("grant permission");
    assert_eq!(grant.status(), 201, "permission grant should be created");

    // A stale cache entry would still 403 here.
    let after = guest
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("after get");
    assert_eq!(
        after.status(),
        200,
        "granting a permission must take effect immediately, not after the cache TTL"
    );
}

async fn step_new_field_is_writable_immediately_not_after_ttl(
    app: &TestApp,
    admin: &reqwest::Client,
    resource_id: Uuid,
) {
    step("new_field_is_writable_immediately_not_after_ttl");

    let (agent, agent_id) = app
        .signup_with_role(
            "Agent Field",
            &unique_email("agent"),
            PASSWORD,
            Some("agent"),
        )
        .await;

    // Warm the cache with a create that predates the `notes` field.
    let warm = agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": base_property_attrs(agent_id),
            }
        }))
        .send()
        .await
        .expect("warm create");
    assert_eq!(warm.status(), 201);

    let field_create = admin
        .post(app.url("/registry/fields"))
        .json(&json!({
            "name": "notes",
            "type": "string",
        }))
        .send()
        .await
        .expect("create field");
    assert_eq!(field_create.status(), 201);
    let field_body: Value = field_create.json().await.expect("field json");
    let field_id = field_body["data"]["id"].as_str().expect("field id");

    let attach = admin
        .post(app.url(&format!("/registry/resources/{resource_id}/fields")))
        .json(&json!({ "field": field_id }))
        .send()
        .await
        .expect("attach field");
    assert_eq!(attach.status(), 201);

    // Permission `fields` is a full replace, so read the current list back
    // and append rather than sending just the new field.
    let perm_list = admin
        .get(app.url(&format!(
            "/registry/permissions?resource_id={resource_id}&role=agent"
        )))
        .send()
        .await
        .expect("list agent permissions");
    assert_eq!(perm_list.status(), 200);
    let perms: Value = perm_list.json().await.expect("perms json");
    let create_permission = perms["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["attributes"]["action"] == json!("create"))
        .expect("agent has a create permission on properties");
    let permission_id = create_permission["id"]
        .as_str()
        .expect("permission id")
        .to_owned();
    let mut fields: Vec<String> = create_permission["attributes"]["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    fields.push("notes".to_owned());

    let perm_patch = admin
        .patch(app.url(&format!("/registry/permissions/{permission_id}")))
        .json(&json!({ "fields": fields }))
        .send()
        .await
        .expect("patch permission fields");
    assert_eq!(perm_patch.status(), 200);

    // A stale cache entry (old field list, old permission fields) would
    // reject `notes` as unknown/disallowed.
    let mut attrs_with_notes = base_property_attrs(agent_id);
    attrs_with_notes["notes"] = json!("call before showing");
    let after = agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": attrs_with_notes,
            }
        }))
        .send()
        .await
        .expect("create with new field");
    let status = after.status();
    let body: Value = after.json().await.expect("create-with-notes json");
    assert_eq!(
        status, 201,
        "the new field + permission update must be usable immediately, \
         not after the cache TTL: {body}"
    );
    assert_eq!(
        body["data"]["attributes"]["notes"],
        json!("call before showing")
    );
}

/// MUST run last: disables `properties` outright, and `resource_context`
/// checks `enabled` before any permission lookup, so every role 404s on it
/// for the rest of the container's life once this runs.
async fn step_resource_disable_takes_effect_immediately_not_after_ttl(
    app: &TestApp,
    admin: &reqwest::Client,
    resource_id: Uuid,
) {
    step("resource_disable_takes_effect_immediately_not_after_ttl");

    let (reader, _reader_id) = app
        .signup_with_role("Reader", &unique_email("reader"), PASSWORD, None)
        .await;

    // Warm the cache with `enabled: true` before flipping it.
    let warm = reader
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("warm get");
    assert_eq!(warm.status(), 200, "resource starts enabled");

    let disable = admin
        .patch(app.url(&format!("/registry/resources/{resource_id}")))
        .json(&json!({ "enabled": false }))
        .send()
        .await
        .expect("disable resource");
    assert_eq!(disable.status(), 200);

    // `resource_context` checks `enabled` before any permission lookup, so a
    // stale cache entry would still return 200 here.
    let after = reader
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("after get");
    assert_eq!(
        after.status(),
        404,
        "disabling a resource must take effect immediately, not after the cache TTL"
    );
}

/// Proves the same invalidation mechanism as the steps above from the other
/// direction: deleting a permission through the admin API clears a warm
/// cache entry immediately, so a request that was previously allowed 403s on
/// the very next try.
///
/// Registers its own `widgets_cache_delete` resource — by this point in the
/// chain `properties` has been disabled for good by the previous step, and
/// the cache is already warm from earlier steps, so the permission delete
/// (unlike the cold-cache seeding elsewhere in this suite) MUST go through
/// the admin metadata API, the only path that calls `invalidate_all()`.
async fn step_deleting_the_permission_makes_the_identical_request_403(
    app: &TestApp,
    admin: &reqwest::Client,
) {
    step("deleting_the_permission_makes_the_identical_request_403");

    let create_resource = admin
        .post(app.url("/registry/resources"))
        .json(&json!({
            "name": "widgets_cache_delete",
            "enabled": true,
            "allow_anonymous_access": false,
        }))
        .send()
        .await
        .expect("create resource");
    assert_eq!(create_resource.status(), 201);
    let resource_body: Value = create_resource.json().await.expect("resource json");
    let resource_id: Uuid = resource_body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("resource id");

    // The admin API only writes registry metadata; the physical table still
    // needs direct provisioning (there's no HTTP endpoint for that).
    let manager = Manager::new(app.pool.clone());
    manager
        .ensure_table("widgets_cache_delete")
        .await
        .expect("ensure_table provisions the physical table");
    manager
        .ensure_data_gin_index("widgets_cache_delete")
        .await
        .expect("ensure_data_gin_index");

    // `title` is already taken by the homes registry this test imported, so
    // pick a definition name that doesn't collide globally.
    let create_field = admin
        .post(app.url("/registry/fields"))
        .json(&json!({
            "name": "widget_label",
            "type": "string",
        }))
        .send()
        .await
        .expect("create field");
    assert_eq!(create_field.status(), 201);
    let field_body: Value = create_field.json().await.expect("field json");
    let field_id = field_body["data"]["id"].as_str().expect("field id");

    let attach_field = admin
        .post(app.url(&format!("/registry/resources/{resource_id}/fields")))
        .json(&json!({ "field": field_id }))
        .send()
        .await
        .expect("attach field");
    assert_eq!(attach_field.status(), 201);

    let grant = admin
        .post(app.url("/registry/permissions"))
        .json(&json!({
            "resource_id": resource_id,
            "role": "member",
            "action": "read",
            "fields": ["widget_label"],
        }))
        .send()
        .await
        .expect("grant permission");
    assert_eq!(grant.status(), 201);
    let permission_body: Value = grant.json().await.expect("grant json");
    let permission_id = permission_body["data"]["id"]
        .as_str()
        .expect("permission id")
        .to_owned();

    let (member, _member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    // Warms the resource cache with the permission in place.
    let warm = member
        .get(app.url("/v1/widgets_cache_delete"))
        .send()
        .await
        .expect("warm get");
    assert_eq!(warm.status(), 200, "read starts allowed");

    // Through the admin HTTP endpoint, not a direct DB write — this is the
    // path that calls `invalidate_all()` and actually clears the warm cache
    // entry from the request above.
    let delete = admin
        .delete(app.url(&format!("/registry/permissions/{permission_id}")))
        .send()
        .await
        .expect("delete permission");
    assert_eq!(delete.status(), 204);

    // A stale cache entry would still return 200 here.
    let after = member
        .get(app.url("/v1/widgets_cache_delete"))
        .send()
        .await
        .expect("after get");
    let error_body = assert_json_api_error(after, 403).await;
    let detail = error_body["errors"][0]["detail"]
        .as_str()
        .expect("error detail is a string");
    assert!(
        detail.contains("member") && detail.contains("read"),
        "error detail should name the role and action: {detail:?}"
    );
}

#[tokio::test]
async fn metadata_cache_invalidation() {
    let app = TestApp::spawn_with_homes_registry().await;
    let admin = app.admin_client().await;
    let resource_id = resource_id_by_name(&app, &admin, "properties").await;

    step_cache_hit_returns_consistent_data_across_repeated_requests(&app).await;
    step_permission_grant_takes_effect_immediately_not_after_ttl(&app, &admin, resource_id).await;
    step_new_field_is_writable_immediately_not_after_ttl(&app, &admin, resource_id).await;
    // MUST run before the final step below — see doc comment above.
    step_resource_disable_takes_effect_immediately_not_after_ttl(&app, &admin, resource_id).await;
    step_deleting_the_permission_makes_the_identical_request_403(&app, &admin).await;
}
