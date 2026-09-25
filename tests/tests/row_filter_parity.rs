//! Row-level scoping is one engine, not two: the rows a permission's `filters`
//! let a role list are exactly the rows it can fetch by id, replace, patch, and
//! delete — and a write may not move a row out of the caller's own scope.
//!
//! Each scenario gets its own app: `metadata_fields.name` is globally unique, so
//! two resources in one container can't both declare `level`/`tier`/`owner_id`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use integration_tests::{ScopedResource, TestApp, signup_homes_roles, step, unique_email};
use kernel::db::{Permissions, PermissionsFilter, Resources, UpdatePermission};
use kernel::types::Patch;
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";
const ROLE: &str = "member";

/// Every test resource carries the three scopeable fields plus `note`, a field
/// no filter mentions, so a patch can touch a row without changing whether it
/// is in scope.
const FIELDS: &[(&str, &str)] = &[
    ("level", "number"),
    ("tier", "string"),
    ("owner_id", "string"),
    ("note", "string"),
];

/// Register `name` scoped by `filters`, seed `rows` in order, and sign a
/// `member`-role caller in. Returns the caller and the seeded ids.
async fn scoped(
    app: &TestApp,
    name: &str,
    filters: Value,
    rows: &[Value],
) -> (reqwest::Client, Vec<Uuid>) {
    app.register_scoped_resource(ScopedResource {
        name,
        role: ROLE,
        actions: &["read", "create", "update", "delete"],
        fields: FIELDS,
        filters: Some(filters),
        checks: None,
    })
    .await;

    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        ids.push(app.seed_row(name, row.clone()).await);
    }

    let (client, _id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;
    (client, ids)
}

async fn index_ids(app: &TestApp, client: &reqwest::Client, resource: &str) -> BTreeSet<String> {
    let response = client
        .get(app.url(&format!("/v1/{resource}")))
        .send()
        .await
        .expect("index request");
    assert_eq!(response.status(), 200, "index should succeed");
    let body: Value = response.json().await.expect("index json");
    body["data"]
        .as_array()
        .expect("data is an array")
        .iter()
        .map(|item| {
            item["id"]
                .as_str()
                .expect("each item carries an id")
                .to_owned()
        })
        .collect()
}

fn id_set(ids: &[Uuid]) -> BTreeSet<String> {
    ids.iter().map(ToString::to_string).collect()
}

/// The contract: `GET /v1/{r}` and `GET /v1/{r}/{id}` agree on every row, and
/// `PUT`/`PATCH`/`DELETE` 404 for exactly the rows the index omits.
async fn assert_parity(
    app: &TestApp,
    client: &reqwest::Client,
    resource: &str,
    all: &[Uuid],
    visible: &[Uuid],
) {
    assert_eq!(
        index_ids(app, client, resource).await,
        id_set(visible),
        "index must return exactly the in-scope rows"
    );

    for id in all {
        let in_scope = visible.contains(id);
        let response = client
            .get(app.url(&format!("/v1/{resource}/{id}")))
            .send()
            .await
            .expect("show request");
        let status = response.status().as_u16();
        if in_scope {
            assert_eq!(status, 200, "a listed row must be fetchable by id ({id})");
            // Replaying the row's own attributes keeps it in scope, so PUT can
            // be checked without changing what the later steps see.
            let body: Value = response.json().await.expect("show json");
            let mut attributes = body["data"]["attributes"]
                .as_object()
                .expect("attributes object")
                .clone();
            attributes.remove("created_at");
            attributes.remove("updated_at");
            let put = client
                .put(app.url(&format!("/v1/{resource}/{id}")))
                .json(&json!({ "data": { "type": resource, "attributes": attributes } }))
                .send()
                .await
                .expect("put request");
            assert_eq!(put.status(), 200, "a listed row must be replaceable ({id})");
        } else {
            assert_eq!(
                status, 404,
                "a row the index omits must not be readable ({id})"
            );
            let put = client
                .put(app.url(&format!("/v1/{resource}/{id}")))
                .json(&json!({ "data": { "type": resource, "attributes": {} } }))
                .send()
                .await
                .expect("put request");
            assert_eq!(
                put.status(),
                404,
                "an out-of-scope row must not be replaceable ({id})"
            );
        }
    }

    for id in all {
        let expected = if visible.contains(id) { 200 } else { 404 };
        let response = client
            .patch(app.url(&format!("/v1/{resource}/{id}")))
            .json(&json!({ "data": { "type": resource, "attributes": { "note": "touched" } } }))
            .send()
            .await
            .expect("patch request");
        assert_eq!(response.status(), expected, "patch parity broke for {id}");
    }

    for id in all {
        let expected = if visible.contains(id) { 204 } else { 404 };
        let response = client
            .delete(app.url(&format!("/v1/{resource}/{id}")))
            .send()
            .await
            .expect("delete request");
        assert_eq!(response.status(), expected, "delete parity broke for {id}");
    }
}

#[tokio::test]
async fn gte_on_a_number_field_does_not_match_a_smaller_value_in_either_path() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "levels_gte",
        json!([{ "field": "level", "operator": "gte", "value": 10 }]),
        &[
            json!({ "level": 9 }),
            json!({ "level": 10 }),
            json!({ "level": 100 }),
        ],
    )
    .await;

    // Compared as text, "9" sorts above "10" and the smaller row leaks.
    assert_parity(&app, &client, "levels_gte", &ids, &[ids[1], ids[2]]).await;
}

#[tokio::test]
async fn eq_on_a_number_field_does_not_match_a_string_of_the_same_digits() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "levels_eq",
        json!([{ "field": "level", "operator": "eq", "value": 10 }]),
        &[
            json!({ "level": 10 }),
            json!({ "level": "10" }),
            json!({ "level": 11 }),
        ],
    )
    .await;

    assert_parity(&app, &client, "levels_eq", &ids, &[ids[0]]).await;
}

#[tokio::test]
async fn neq_hides_a_row_whose_scoped_field_is_absent_in_both_paths() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "tiers_neq",
        json!([{ "field": "tier", "operator": "neq", "value": "gold" }]),
        &[
            json!({ "tier": "silver" }),
            json!({ "tier": "gold" }),
            json!({ "note": "no tier at all" }),
            json!({ "tier": null }),
        ],
    )
    .await;

    assert_parity(&app, &client, "tiers_neq", &ids, &[ids[0]]).await;
}

#[tokio::test]
async fn nin_hides_a_row_whose_scoped_field_is_absent_in_both_paths() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "tiers_nin",
        json!([{ "field": "tier", "operator": "nin", "value": ["gold", "black"] }]),
        &[
            json!({ "tier": "silver" }),
            json!({ "tier": "gold" }),
            json!({ "tier": "black" }),
            json!({ "note": "no tier at all" }),
        ],
    )
    .await;

    assert_parity(&app, &client, "tiers_nin", &ids, &[ids[0]]).await;
}

#[tokio::test]
async fn is_null_matches_both_an_absent_key_and_a_json_null() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "tiers_is_null",
        json!([{ "field": "tier", "operator": "is_null" }]),
        &[
            json!({ "note": "no tier at all" }),
            json!({ "tier": null }),
            json!({ "tier": "silver" }),
        ],
    )
    .await;

    assert_parity(&app, &client, "tiers_is_null", &ids, &[ids[0], ids[1]]).await;
}

#[tokio::test]
async fn is_not_null_matches_only_a_present_non_null_value() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "tiers_is_not_null",
        json!([{ "field": "tier", "operator": "is_not_null" }]),
        &[
            json!({ "tier": "silver" }),
            json!({ "tier": null }),
            json!({ "note": "no tier at all" }),
        ],
    )
    .await;

    assert_parity(&app, &client, "tiers_is_not_null", &ids, &[ids[0]]).await;
}

/// `gt`, `lt`, `lte` and `in` share the parity contract; one app covers all four
/// because each resource names its own fields.
#[tokio::test]
async fn the_remaining_operators_agree_between_index_and_show() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "levels_rest",
        json!([
            { "field": "level", "operator": "gt", "value": 5 },
            { "field": "level", "operator": "lte", "value": 20 },
            { "field": "tier", "operator": "in", "value": ["silver", "gold"] }
        ]),
        &[
            json!({ "level": 10, "tier": "silver" }),
            json!({ "level": 5, "tier": "silver" }),
            json!({ "level": 21, "tier": "gold" }),
            json!({ "level": 10, "tier": "bronze" }),
            json!({ "level": 20, "tier": "gold" }),
        ],
    )
    .await;

    assert_parity(&app, &client, "levels_rest", &ids, &[ids[0], ids[4]]).await;
}

#[tokio::test]
async fn a_claim_scoped_filter_shows_only_the_callers_own_rows_in_both_paths() {
    let app = TestApp::spawn().await;
    app.register_scoped_resource(ScopedResource {
        name: "owned_rows",
        role: ROLE,
        actions: &["read", "create", "update", "delete"],
        fields: FIELDS,
        filters: Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
        checks: None,
    })
    .await;

    let (client, caller_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;
    let mine = app
        .seed_row("owned_rows", json!({ "owner_id": caller_id.to_string() }))
        .await;
    let theirs = app
        .seed_row(
            "owned_rows",
            json!({ "owner_id": Uuid::new_v4().to_string() }),
        )
        .await;
    let unowned = app
        .seed_row("owned_rows", json!({ "note": "orphan" }))
        .await;

    assert_parity(
        &app,
        &client,
        "owned_rows",
        &[mine, theirs, unowned],
        &[mine],
    )
    .await;
}

#[tokio::test]
async fn a_filter_on_a_field_the_resource_does_not_have_matches_nothing() {
    let app = TestApp::spawn().await;
    let (client, ids) = scoped(
        &app,
        "ghost_scoped",
        json!([{ "field": "not_a_field", "operator": "eq", "value": "anything" }]),
        &[json!({ "tier": "silver" }), json!({ "level": 1 })],
    )
    .await;

    assert_parity(&app, &client, "ghost_scoped", &ids, &[]).await;
}

#[tokio::test]
async fn create_is_rejected_when_the_new_row_would_be_outside_the_callers_scope() {
    let app = TestApp::spawn().await;
    app.register_scoped_resource(ScopedResource {
        name: "owned_creates",
        role: ROLE,
        actions: &["read", "create"],
        fields: FIELDS,
        filters: Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
        checks: None,
    })
    .await;
    let (client, caller_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    let rejected = client
        .post(app.url("/v1/owned_creates"))
        .json(&json!({
            "data": {
                "type": "owned_creates",
                "attributes": { "owner_id": Uuid::new_v4().to_string() }
            }
        }))
        .send()
        .await
        .expect("create request");
    assert_eq!(
        rejected.status(),
        422,
        "a row the caller could not read back must be refused"
    );
    let body: Value = rejected.json().await.expect("error json");
    assert_eq!(
        body["errors"][0]["code"],
        json!("scope_violation"),
        "{body}"
    );

    let accepted = client
        .post(app.url("/v1/owned_creates"))
        .json(&json!({
            "data": {
                "type": "owned_creates",
                "attributes": { "owner_id": caller_id.to_string() }
            }
        }))
        .send()
        .await
        .expect("create request");
    assert_eq!(accepted.status(), 201, "an in-scope row is still creatable");

    assert_eq!(
        index_ids(&app, &client, "owned_creates").await.len(),
        1,
        "the refused create must not have landed"
    );
}

#[tokio::test]
async fn patching_a_scoped_field_out_of_scope_is_rejected_and_leaves_the_row_unchanged() {
    let app = TestApp::spawn().await;
    app.register_scoped_resource(ScopedResource {
        name: "owned_patches",
        role: ROLE,
        actions: &["read", "update"],
        fields: FIELDS,
        filters: Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
        checks: None,
    })
    .await;
    let (client, caller_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;
    let id = app
        .seed_row(
            "owned_patches",
            json!({ "owner_id": caller_id.to_string(), "note": "before" }),
        )
        .await;

    let response = client
        .patch(app.url(&format!("/v1/owned_patches/{id}")))
        .json(&json!({
            "data": {
                "type": "owned_patches",
                "attributes": { "owner_id": Uuid::new_v4().to_string(), "note": "after" }
            }
        }))
        .send()
        .await
        .expect("patch request");
    assert_eq!(
        response.status(),
        422,
        "a patch must not move a row out of the caller's scope"
    );
    let body: Value = response.json().await.expect("error json");
    assert_eq!(
        body["errors"][0]["code"],
        json!("scope_violation"),
        "{body}"
    );

    let after: Value = client
        .get(app.url(&format!("/v1/owned_patches/{id}")))
        .send()
        .await
        .expect("show request")
        .json()
        .await
        .expect("show json");
    assert_eq!(
        after["data"]["attributes"]["owner_id"],
        json!(caller_id.to_string()),
        "owner must be untouched"
    );
    assert_eq!(
        after["data"]["attributes"]["note"],
        json!("before"),
        "nothing from the refused patch may persist"
    );
}

#[tokio::test]
async fn import_is_rejected_when_rows_would_land_outside_the_callers_scope() {
    let app = TestApp::spawn().await;
    app.register_scoped_resource(ScopedResource {
        name: "owned_imports",
        role: ROLE,
        actions: &["read", "import"],
        fields: FIELDS,
        filters: Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
        checks: None,
    })
    .await;
    let (client, caller_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    let stranger = Uuid::new_v4();
    let mixed = format!("owner_id,note\n{caller_id},mine\n{stranger},not mine\n");
    let response = client
        .post(app.url("/v1/owned_imports/import"))
        .query(&[("action", "import")])
        .body(mixed)
        .send()
        .await
        .expect("import request");
    assert_eq!(
        response.status(),
        422,
        "one out-of-scope row rejects the whole upload"
    );
    let body: Value = response.json().await.expect("error json");
    assert_eq!(
        body["errors"][0]["code"],
        json!("scope_violation"),
        "{body}"
    );

    let (staged,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_csv_imports")
        .fetch_one(app.pg())
        .await
        .expect("count staged imports");
    assert_eq!(staged, 0, "a refused import must not stage anything");

    let all_mine = format!("owner_id,note\n{caller_id},mine\n{caller_id},also mine\n");
    let accepted = client
        .post(app.url("/v1/owned_imports/import"))
        .query(&[("action", "import")])
        .body(all_mine)
        .send()
        .await
        .expect("import request");
    assert_eq!(
        accepted.status(),
        202,
        "an in-scope upload still dispatches"
    );
}

#[tokio::test]
async fn an_authenticated_user_with_no_role_gets_403_not_the_anonymous_grant() {
    let app = TestApp::spawn().await;
    app.register_scoped_resource(ScopedResource {
        name: "anon_granted",
        role: "anonymous",
        actions: &["read"],
        fields: FIELDS,
        filters: None,
        checks: None,
    })
    .await;
    app.seed_row("anon_granted", json!({ "tier": "silver" }))
        .await;

    let (client, user_id) = app
        .signup_with_role("Roleless", &unique_email("roleless"), PASSWORD, None)
        .await;
    sqlx::query("UPDATE metadata_users SET role = NULL WHERE id = $1")
        .bind(user_id)
        .execute(app.pg())
        .await
        .expect("clear the user's role");

    let response = client
        .get(app.url("/v1/anon_granted"))
        .send()
        .await
        .expect("index request");
    assert_eq!(
        response.status(),
        403,
        "a credential with no role must not borrow the anonymous grant"
    );
    let body: Value = response.json().await.expect("error json");
    assert_eq!(
        body["errors"][0]["detail"],
        json!("authenticated identity has no role"),
        "{body}"
    );
}

#[tokio::test]
async fn include_sideload_hides_a_target_row_the_role_cannot_read() {
    let app = TestApp::spawn_with_homes_registry().await;
    let roles = signup_homes_roles(&app).await;
    mirror_user(&app, roles.agent_id, "agent").await;
    mirror_user(&app, roles.user_id, "user").await;

    step("scope users.read to agents only");
    scope_users_read_to_agents(&app).await;

    let readable = app
        .seed_row(
            "properties",
            json!({ "title": "Listed by an agent", "listed_by": roles.agent_id.to_string() }),
        )
        .await;
    let hidden = app
        .seed_row(
            "properties",
            json!({ "title": "Listed by a plain user", "listed_by": roles.user_id.to_string() }),
        )
        .await;

    let body: Value = roles
        .user
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("list properties")
        .json()
        .await
        .expect("list json");

    let included: BTreeSet<String> = body["included"]
        .as_array()
        .expect("included array")
        .iter()
        .map(|item| item["id"].as_str().expect("included id").to_owned())
        .collect();
    assert_eq!(
        included,
        BTreeSet::from([roles.agent_id.to_string()]),
        "only the in-scope target may be sideloaded: {body}"
    );

    let linkage = |id: Uuid| -> Value {
        body["data"]
            .as_array()
            .expect("data array")
            .iter()
            .find(|item| item["id"] == json!(id.to_string()))
            .expect("row present in the list")["relationships"]["listed_by"]["data"]
            .clone()
    };
    assert_eq!(linkage(readable)["id"], json!(roles.agent_id.to_string()));
    assert_eq!(
        linkage(hidden),
        Value::Null,
        "an unreadable target must linkage-null, not leak: {body}"
    );
}

async fn mirror_user(app: &TestApp, id: Uuid, primary_role: &str) {
    sqlx::query(
        r#"INSERT INTO "users" (id, data) VALUES ($1, $2)
           ON CONFLICT (id) DO UPDATE SET data = EXCLUDED.data"#,
    )
    .bind(id)
    .bind(json!({
        "name": "Mirrored",
        "email": unique_email("mirror"),
        "image": null,
        "primary_role": primary_role,
    }))
    .execute(app.pg())
    .await
    .expect("mirror user into the users resource");
}

/// Narrow the `user` role's read on `users` so only mirrored agents qualify.
/// The include resolver loads its target through `Resources::find`, not the
/// request-scoped metadata cache, so this takes effect on the next request.
async fn scope_users_read_to_agents(app: &TestApp) {
    let users = Resources::new(app.db())
        .find("users")
        .await
        .expect("find users resource")
        .expect("users resource exists");
    let permissions = Permissions::new(app.db());
    let read = permissions
        .list(PermissionsFilter {
            resource_id: Some(users.resource.id),
            role: Some("user".to_owned()),
        })
        .await
        .expect("list user permissions")
        .into_iter()
        .find(|p| p.action == "read")
        .expect("user.users.read comes from the fixture");
    permissions
        .update(
            read.id,
            UpdatePermission {
                filters: Patch::Set(
                    json!([{ "field": "primary_role", "operator": "eq", "value": "agent" }]),
                ),
                ..Default::default()
            },
        )
        .await
        .expect("update permission")
        .expect("permission row exists");
}

/// `metadata_fields.name` is unique per database, so each dated resource in one
/// test declares field names of its own. Registers, seeds `rows`, returns ids.
async fn register_dated(
    app: &TestApp,
    name: &str,
    fields: &[(&str, &str)],
    filters: Value,
    rows: &[Value],
) -> Vec<Uuid> {
    app.register_scoped_resource(ScopedResource {
        name,
        role: ROLE,
        actions: &["read", "create", "update", "delete"],
        fields,
        filters: Some(filters),
        checks: None,
    })
    .await;

    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        ids.push(app.seed_row(name, row.clone()).await);
    }
    ids
}

/// The read half of [`assert_parity`], for a resource with no spare writable
/// field to patch.
async fn assert_read_parity(
    app: &TestApp,
    client: &reqwest::Client,
    resource: &str,
    all: &[Uuid],
    visible: &[Uuid],
) {
    assert_eq!(
        index_ids(app, client, resource).await,
        id_set(visible),
        "index must return exactly the in-scope rows"
    );
    for id in all {
        let expected = if visible.contains(id) { 200 } else { 404 };
        let response = client
            .get(app.url(&format!("/v1/{resource}/{id}")))
            .send()
            .await
            .expect("show request");
        assert_eq!(
            response.status(),
            expected,
            "show must agree with the index for {id}"
        );
    }
}

#[tokio::test]
async fn datetime_row_scopes_compare_as_timestamps_in_both_paths() {
    let app = TestApp::spawn().await;

    let gt = register_dated(
        &app,
        "dated_gt",
        &[("due_at", "datetime"), ("note", "string")],
        json!([{ "field": "due_at", "operator": "gt", "value": "2024-06-01T00:00:00Z" }]),
        &[
            json!({ "due_at": "2024-05-01T00:00:00Z" }),
            json!({ "due_at": "2024-06-15T12:00:00Z" }),
            json!({ "due_at": "2025-01-01T00:00:00Z" }),
        ],
    )
    .await;
    let lte = register_dated(
        &app,
        "dated_lte",
        &[("starts_at", "datetime")],
        json!([{ "field": "starts_at", "operator": "lte", "value": "2024-06-01T00:00:00Z" }]),
        &[
            json!({ "starts_at": "2024-05-01T00:00:00Z" }),
            json!({ "starts_at": "2024-06-01T00:00:00Z" }),
            json!({ "starts_at": "2024-07-01T00:00:00Z" }),
        ],
    )
    .await;
    let eq = register_dated(
        &app,
        "dated_eq",
        &[("ends_at", "datetime")],
        json!([{ "field": "ends_at", "operator": "eq", "value": "2024-06-01T00:00:00Z" }]),
        &[
            json!({ "ends_at": "2024-06-01T00:00:00Z" }),
            json!({ "ends_at": "2024-06-02T00:00:00Z" }),
        ],
    )
    .await;

    let (client, _id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    step("datetime_gt");
    assert_parity(&app, &client, "dated_gt", &gt, &[gt[1], gt[2]]).await;
    step("datetime_lte");
    assert_read_parity(&app, &client, "dated_lte", &lte, &[lte[0], lte[1]]).await;
    step("datetime_eq");
    assert_read_parity(&app, &client, "dated_eq", &eq, &[eq[0]]).await;
}

/// A row whose datetime field holds something Postgres cannot read as a
/// timestamp must simply not match — casting it would abort the whole statement
/// and turn one bad row into a 500 for every request.
#[tokio::test]
async fn a_datetime_row_scope_skips_values_it_cannot_read_instead_of_failing() {
    let app = TestApp::spawn().await;

    let ids = register_dated(
        &app,
        "dated_junk",
        &[("due_at", "datetime"), ("note", "string")],
        json!([{ "field": "due_at", "operator": "gt", "value": "2024-01-01T00:00:00Z" }]),
        &[
            json!({ "due_at": "2024-06-15T12:00:00Z" }),
            json!({ "due_at": "tomorrow" }),
            json!({ "due_at": "2024-13-45T00:00:00Z" }),
            json!({ "due_at": 1_717_200_000 }),
            // A bare time reads as a datetime to the jsonpath engine but not to
            // `::timestamptz`, so it has its own case here.
            json!({ "due_at": "12:34:56" }),
            json!({ "note": "no date at all" }),
        ],
    )
    .await;

    let (client, _id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    assert_eq!(
        index_ids(&app, &client, "dated_junk").await,
        id_set(&[ids[0]]),
        "only the row with a readable timestamp is in scope"
    );

    for id in &ids[1..] {
        let response = client
            .get(app.url(&format!("/v1/dated_junk/{id}")))
            .send()
            .await
            .expect("show request");
        assert_eq!(
            response.status(),
            404,
            "an unreadable value must be out of scope, not an error ({id})"
        );
    }
}

/// A permission's own literal is hand-authored too, so it can be a value
/// Postgres cannot read. The clause has to match nothing rather than abort every
/// request against the resource.
#[tokio::test]
async fn a_permission_with_an_unreadable_timestamp_literal_matches_nothing_instead_of_failing() {
    let app = TestApp::spawn().await;

    let ids = register_dated(
        &app,
        "dated_bad_literal",
        &[("closes_at", "datetime")],
        json!([{ "field": "closes_at", "operator": "gt", "value": "tomorrow" }]),
        &[
            json!({ "closes_at": "2024-06-15T12:00:00Z" }),
            json!({ "closes_at": "2025-01-01T00:00:00Z" }),
        ],
    )
    .await;

    let (client, _id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    assert!(
        index_ids(&app, &client, "dated_bad_literal")
            .await
            .is_empty(),
        "a clause the permission itself got wrong must match no rows"
    );
    for id in &ids {
        let response = client
            .get(app.url(&format!("/v1/dated_bad_literal/{id}")))
            .send()
            .await
            .expect("show request");
        assert_eq!(
            response.status(),
            404,
            "an unusable clause must hide the row, not error ({id})"
        );
    }
}

/// The public `?field__op=` filters render through the same builder as a row
/// scope, so a datetime comparison there must be a timestamp comparison too —
/// and a value Postgres could not read must be a 400, not a 500.
#[tokio::test]
async fn public_datetime_filters_compare_as_timestamps_and_reject_unreadable_values() {
    let app = TestApp::spawn().await;

    let ids = register_dated(
        &app,
        "dated_query",
        &[("due_at", "datetime")],
        json!([{ "field": "due_at", "operator": "is_not_null" }]),
        &[
            json!({ "due_at": "2024-05-01T00:00:00Z" }),
            json!({ "due_at": "2024-06-15T12:00:00Z" }),
            json!({ "due_at": "2025-01-01T00:00:00Z" }),
        ],
    )
    .await;

    let (client, _id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    let filtered = |query: &str| {
        let url = app.url(&format!("/v1/dated_query?{query}"));
        let client = client.clone();
        async move {
            let response = client.get(url).send().await.expect("filtered index");
            let status = response.status().as_u16();
            let body: Value = response.json().await.expect("index json");
            (status, body)
        }
    };

    let (status, body) = filtered("due_at__gt=2024-06-01T00:00:00Z").await;
    assert_eq!(status, 200, "{body}");
    let got: BTreeSet<String> = body["data"]
        .as_array()
        .expect("data array")
        .iter()
        .map(|item| item["id"].as_str().expect("id").to_owned())
        .collect();
    assert_eq!(got, id_set(&[ids[1], ids[2]]), "{body}");

    // A bare date is a form Postgres accepts, so the API accepts it too.
    let (status, body) = filtered("due_at__lt=2024-06-01").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["data"].as_array().expect("data array").len(),
        1,
        "{body}"
    );

    let (status, body) = filtered("due_at__gt=banana").await;
    assert_eq!(
        status, 400,
        "an unreadable filter value must be a 400: {body}"
    );
    assert_eq!(body["errors"][0]["code"], json!("invalid_value"), "{body}");
}

/// A bulk import is scope-checked in one statement, not one per row: with fifty
/// thousand rows allowed, a round trip each would dominate the request. The
/// rejection also has to say which row, or an operator has to bisect the file.
#[tokio::test]
async fn a_large_import_is_rejected_by_row_number_without_a_round_trip_each() {
    const ROWS: usize = 1_000;
    /// Zero-based; the error quotes it one-based, the way the file reads.
    const OFFENDING: usize = 617;

    let app = TestApp::spawn().await;
    app.register_scoped_resource(ScopedResource {
        name: "owned_bulk",
        role: ROLE,
        actions: &["read", "import"],
        fields: FIELDS,
        filters: Some(json!([{ "field": "owner_id", "operator": "eq", "claim": "id" }])),
        checks: None,
    })
    .await;
    let (client, caller_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some(ROLE))
        .await;

    let stranger = Uuid::new_v4();
    let mut csv = String::from("owner_id,note\n");
    for row in 0..ROWS {
        let owner = if row == OFFENDING {
            stranger
        } else {
            caller_id
        };
        writeln!(csv, "{owner},row {row}").expect("write to a String");
    }

    let started = Instant::now();
    let response = client
        .post(app.url("/v1/owned_bulk/import"))
        .query(&[("action", "import")])
        .body(csv)
        .send()
        .await
        .expect("import request");
    let elapsed = started.elapsed();

    assert_eq!(
        response.status(),
        422,
        "one out-of-scope row rejects the lot"
    );
    let body: Value = response.json().await.expect("error json");
    assert_eq!(
        body["errors"][0]["code"],
        json!("scope_violation"),
        "{body}"
    );
    let detail = body["errors"][0]["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains(&format!("row {}", OFFENDING + 1)),
        "the rejection must name the offending row: {body}"
    );

    let (staged,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_csv_imports")
        .fetch_one(app.pg())
        .await
        .expect("count staged imports");
    assert_eq!(staged, 0, "a refused import must not stage anything");

    assert!(
        elapsed < Duration::from_secs(10),
        "{ROWS} rows took {elapsed:?}; the scope check should be one statement"
    );
}

/// A list value that cannot be the field's type has to be refused at the edge:
/// it would otherwise reach Postgres as `'{{abc}}'::numeric[]` and come back as
/// a 500 for what is plainly a bad request.
#[tokio::test]
async fn a_list_filter_value_of_the_wrong_type_is_a_400_not_a_500() {
    let app = TestApp::spawn().await;
    let (client, _ids) = scoped(
        &app,
        "typed_lists",
        json!([{ "field": "tier", "operator": "eq", "value": "gold" }]),
        &[json!({ "tier": "gold", "level": 1 })],
    )
    .await;

    for query in [
        "level__in=[\"abc\"]",
        "level__nin=[\"abc\",\"def\"]",
        "level__in=[true]",
    ] {
        let response = client
            .get(app.url(&format!("/v1/typed_lists?{query}")))
            .send()
            .await
            .expect("filtered index");
        let status = response.status().as_u16();
        let body: Value = response.json().await.expect("error json");
        assert_eq!(status, 400, "{query}: {body}");
        assert_eq!(body["errors"][0]["code"], json!("invalid_value"), "{body}");
    }

    // The same operators still work with values the field can actually hold.
    let response = client
        .get(app.url("/v1/typed_lists?level__in=[1,2]"))
        .send()
        .await
        .expect("filtered index");
    assert_eq!(response.status(), 200);
}
