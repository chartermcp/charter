//! Checks that the live handlers match what the generated `OpenAPI` spec
//! advertises — a handler can't gain or lose a verb, required attribute,
//! enum value, or auth requirement without one of these tests failing.
//!
//! All steps share one app and one spec fetch, since none of them mutate the
//! registry.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use integration_tests::{TestApp, step, unique_email};
use reqwest::Method;
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// One client per role plus the ids we need to satisfy ownership checks.
struct Roles {
    public: reqwest::Client,
    user: reqwest::Client,
    agent: reqwest::Client,
    agent_id: Uuid,
    admin: reqwest::Client,
}

/// Descend a JSON document by a fixed key path. Mirrors the helper in
/// `openapi.rs`; kept local so the two suites stay independent.
fn walk<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = root;
    for segment in path {
        cur = cur.get(*segment)?;
    }
    Some(cur)
}

/// A complete, valid `properties` attribute set owned by the agent. Steps clone
/// this and drop/override keys to provoke specific failures.
fn valid_property_attrs(agent_id: Uuid) -> Map<String, Value> {
    let Value::Object(map) = json!({
        "title": "Conformance Cottage",
        "price": 500_000,
        "bedrooms": 3,
        "bathrooms": 2,
        "property_type": "house",
        "status": "active",
        "address": "1 Conformance Way",
        "city": "Austin",
        "state": "TX",
        "zip_code": "78701",
        "listed_by": agent_id.to_string(),
    }) else {
        unreachable!("literal is an object")
    };
    map
}

async fn create_property(app: &TestApp, roles: &Roles) -> Uuid {
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": { "type": "properties", "attributes": valid_property_attrs(roles.agent_id) }
        }))
        .send()
        .await
        .expect("agent create property");
    assert_eq!(
        response.status(),
        201,
        "seed property should create: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("create json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("created id")
}

async fn step_item_path_documents_every_routed_verb(app: &TestApp, roles: &Roles, spec: &Value) {
    step("item_path_documents_every_routed_verb");

    // A real, agent-owned property so item-path verbs hit a live row
    // (GET/PUT/PATCH -> 200, DELETE -> 204) rather than a record-not-found
    // 404, keeping "is this route wired?" unambiguous.
    let id = create_property(app, roles).await;
    let item = app.url(&format!("/v1/properties/{id}"));
    let full = json!({
        "data": { "type": "properties", "attributes": valid_property_attrs(roles.agent_id) }
    });
    let patch = json!({
        "data": { "type": "properties", "attributes": { "title": "Conformance Patched" } }
    });

    // Order matters — DELETE last, since it removes the row.
    let probes = [
        ("get", roles.agent.get(&item).send().await),
        ("patch", roles.agent.patch(&item).json(&patch).send().await),
        ("put", roles.agent.put(&item).json(&full).send().await),
        ("delete", roles.agent.delete(&item).send().await),
    ];

    // Any verb the router serves (status != 405) must be documented on the
    // spec's item path — catches a handler added without regenerating the spec.
    #[expect(clippy::literal_string_with_formatting_args)] // URL path template, not a format string
    let spec_item = &spec["paths"]["/v1/properties/{id}"];
    for (verb, result) in probes {
        let status = result.unwrap_or_else(|e| panic!("{verb} probe transport error: {e}"));
        assert_ne!(
            status.status().as_u16(),
            405,
            "{verb} on /v1/properties/{{id}} is routed but returned 405"
        );
        assert!(
            spec_item[verb].is_object(),
            "handler serves {verb} on /v1/properties/{{id}} (status {}), but the spec omits it — \
             regenerate the OpenAPI item-path operations",
            status.status()
        );
    }
}

async fn step_collection_path_documents_routed_verbs(app: &TestApp, roles: &Roles, spec: &Value) {
    step("collection_path_documents_routed_verbs");

    let collection = app.url("/v1/properties");

    let get_status = roles
        .agent
        .get(&collection)
        .send()
        .await
        .expect("collection get")
        .status();
    let post_status = roles
        .agent
        .post(&collection)
        .json(&json!({ "data": { "type": "properties", "attributes": {} } }))
        .send()
        .await
        .expect("collection post")
        .status();

    assert_ne!(get_status.as_u16(), 405, "GET collection is routed");
    assert_ne!(post_status.as_u16(), 405, "POST collection is routed");
    let spec_collection = &spec["paths"]["/v1/properties"];
    assert!(
        spec_collection["get"].is_object(),
        "spec documents GET /v1/properties"
    );
    assert!(
        spec_collection["post"].is_object(),
        "spec documents POST /v1/properties"
    );
}

async fn step_every_documented_resource_route_is_served(
    app: &TestApp,
    roles: &Roles,
    spec: &Value,
) {
    step("every_documented_resource_route_is_served");

    // Skip `{id}` items (a record-not-found 404 is indistinguishable from a
    // route-missing 404 by status alone) and `/import` (needs a query+CSV
    // body); both are covered by the parity test above and the metadata suite.
    let paths = spec["paths"].as_object().expect("paths object");

    for (path, ops) in paths {
        if !path.starts_with("/v1/")
            || path.starts_with("/v1/metadata")
            || path.contains("{id}")
            || path.ends_with("/import")
        {
            continue;
        }
        let ops = ops.as_object().expect("operations object");
        for method in ops.keys() {
            let m = Method::from_bytes(method.to_uppercase().as_bytes())
                .unwrap_or_else(|_| panic!("unexpected method `{method}` in spec for {path}"));
            let url = app.url(path);
            let mut req = roles.agent.request(m.clone(), &url);
            if matches!(m, Method::POST | Method::PUT | Method::PATCH) {
                req = req.json(&json!({ "data": { "type": "properties", "attributes": {} } }));
            }
            let status = req
                .send()
                .await
                .unwrap_or_else(|e| panic!("{method} {path} transport error: {e}"))
                .status()
                .as_u16();
            assert_ne!(
                status, 404,
                "documented route {method} {path} returned route-missing 404"
            );
            assert_ne!(
                status, 405,
                "documented route {method} {path} is not served (405)"
            );
        }
    }
}

fn create_attributes_schema(spec: &Value) -> &Value {
    walk(
        spec,
        &[
            "paths",
            "/v1/properties",
            "post",
            "requestBody",
            "content",
            "application/vnd.api+json",
            "schema",
            "properties",
            "data",
            "properties",
            "attributes",
        ],
    )
    .expect("create attributes schema present in spec")
}

async fn step_spec_required_attributes_are_enforced(app: &TestApp, roles: &Roles, spec: &Value) {
    step("spec_required_attributes_are_enforced");

    let required: Vec<String> = create_attributes_schema(spec)["required"]
        .as_array()
        .expect("required array")
        .iter()
        .map(|v| v.as_str().expect("required name").to_owned())
        .collect();
    assert!(
        !required.is_empty(),
        "properties should declare required attributes"
    );

    // A create that omits *only* one required key must 422 with an error
    // pointing at that field — catches the handler drifting from the spec.
    for field in &required {
        let mut attrs = valid_property_attrs(roles.agent_id);
        attrs.remove(field);
        let response = roles
            .agent
            .post(app.url("/v1/properties"))
            .json(&json!({ "data": { "type": "properties", "attributes": attrs } }))
            .send()
            .await
            .expect("agent create missing-required");
        assert_eq!(
            response.status(),
            422,
            "omitting required `{field}` must be 422"
        );
        let body: Value = response.json().await.expect("validation body");
        let pointer = format!("/data/attributes/{field}");
        let flagged = body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["source"]["pointer"].as_str() == Some(pointer.as_str()));
        assert!(
            flagged,
            "missing `{field}` should flag {pointer}, got {body}"
        );
    }
}

async fn step_spec_enum_values_match_handler(app: &TestApp, roles: &Roles, spec: &Value) {
    step("spec_enum_values_match_handler");

    let enum_values: Vec<String> =
        create_attributes_schema(spec)["properties"]["property_type"]["enum"]
            .as_array()
            .expect("property_type enum array")
            .iter()
            .map(|v| v.as_str().expect("enum string").to_owned())
            .collect();
    assert!(
        !enum_values.is_empty(),
        "property_type should have enum values"
    );

    // Negative: a value outside the documented enum is rejected.
    let mut bad = valid_property_attrs(roles.agent_id);
    bad.insert("property_type".into(), json!("not-a-real-type"));
    let bad_resp = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": { "type": "properties", "attributes": bad } }))
        .send()
        .await
        .expect("agent create bad enum");
    assert_eq!(bad_resp.status(), 422, "value outside the enum must be 422");
    let bad_body: Value = bad_resp.json().await.expect("bad enum body");
    assert!(
        bad_body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["source"]["pointer"]
                .as_str()
                .is_some_and(|p| p.ends_with("/property_type"))),
        "bad enum should flag property_type: {bad_body}"
    );

    // Positive: every documented enum value is actually accepted.
    for (i, value) in enum_values.iter().enumerate() {
        let mut attrs = valid_property_attrs(roles.agent_id);
        attrs.insert("property_type".into(), json!(value));
        attrs.insert("title".into(), json!(format!("Enum case {i}")));
        attrs.insert("address".into(), json!(format!("{i} Enum St")));
        let response = roles
            .agent
            .post(app.url("/v1/properties"))
            .json(&json!({ "data": { "type": "properties", "attributes": attrs } }))
            .send()
            .await
            .expect("agent create good enum");
        assert_eq!(
            response.status(),
            201,
            "documented enum value `{value}` must be accepted: {:?}",
            response.text().await.ok()
        );
    }
}

async fn step_metadata_security_scheme_is_enforced(app: &TestApp, roles: &Roles, spec: &Value) {
    step("metadata_security_scheme_is_enforced");

    let security = &spec["paths"]["/v1/metadata/resources"]["get"]["security"];
    let advertises_bearer = security
        .as_array()
        .expect("security array")
        .iter()
        .any(|req| req.get("BearerAuth").is_some());
    assert!(
        advertises_bearer,
        "spec must mark metadata GET as BearerAuth: {security}"
    );

    // The handler must enforce exactly that contract.
    let path = app.url("/v1/metadata/resources");
    let anon = roles.public.get(&path).send().await.expect("anon metadata");
    assert_eq!(anon.status(), 401, "anonymous metadata read is 401");

    // A data-plane credential gets the same 401 as no credential: it is not a
    // control-plane identity, regardless of the role it carries.
    let non_admin = roles.user.get(&path).send().await.expect("user metadata");
    assert_eq!(non_admin.status(), 401, "non-admin metadata read is 401");

    let admin = roles.admin.get(&path).send().await.expect("admin metadata");
    assert_eq!(admin.status(), 200, "admin metadata read is 200");
}

async fn step_registry_flag_requires_admin(app: &TestApp, roles: &Roles) {
    step("registry_flag_requires_admin");

    let path = app.url("/openapi.json?registry=true");

    // The base spec is intentionally public, but `?registry=true` documents
    // the admin-only `/v1/metadata/*` path shapes, so it needs the same
    // credential the routes themselves require.
    let anon = roles
        .public
        .get(&path)
        .send()
        .await
        .expect("anon registry-flag request");
    assert_eq!(
        anon.status(),
        401,
        "?registry=true without a credential must be 401"
    );

    let non_admin = roles
        .user
        .get(&path)
        .send()
        .await
        .expect("non-admin registry-flag request");
    assert_eq!(
        non_admin.status(),
        401,
        "?registry=true with a data-plane (non-admin) credential must be 401"
    );

    let admin = roles
        .admin
        .get(&path)
        .send()
        .await
        .expect("admin registry-flag request");
    assert_eq!(
        admin.status(),
        200,
        "?registry=true with an admin credential must be 200"
    );
    let body: Value = admin.json().await.expect("admin registry-flag body");
    assert!(
        body["paths"]["/v1/metadata/resources"].is_object(),
        "admin-gated spec should document /v1/metadata/resources: {body}"
    );
}

fn step_description_does_not_claim_item_verbs_unimplemented(spec: &Value) {
    step("description_does_not_claim_item_verbs_unimplemented");

    let description = spec["info"]["description"]
        .as_str()
        .expect("info.description present")
        .to_ascii_lowercase();

    assert!(
        !description.contains("patch/delete"),
        "info.description still claims PATCH/DELETE are unimplemented: {description}"
    );
}

#[tokio::test]
async fn openapi_spec_matches_live_handlers() {
    let app = TestApp::spawn_with_homes_registry().await;

    let (user, _user_id) = app
        .signup_with_role(
            "Reg User",
            &unique_email("user"),
            "correct-horse-battery-staple",
            None,
        )
        .await;
    let (agent, agent_id) = app
        .signup_with_role(
            "Agent",
            &unique_email("agent"),
            "correct-horse-battery-staple",
            Some("agent"),
        )
        .await;
    let admin = app.admin_client().await;

    let roles = Roles {
        public: reqwest::Client::new(),
        user,
        agent,
        agent_id,
        admin,
    };

    step_registry_flag_requires_admin(&app, &roles).await;

    // `?registry=true` requires an admin credential (see the step above), so
    // fetch the registry-inclusive spec through the admin client.
    let spec: Value = roles
        .admin
        .get(app.url("/openapi.json?registry=true"))
        .send()
        .await
        .expect("openapi.json?registry=true request")
        .json()
        .await
        .expect("openapi.json body");

    step_item_path_documents_every_routed_verb(&app, &roles, &spec).await;
    step_collection_path_documents_routed_verbs(&app, &roles, &spec).await;
    step_every_documented_resource_route_is_served(&app, &roles, &spec).await;
    step_spec_required_attributes_are_enforced(&app, &roles, &spec).await;
    step_spec_enum_values_match_handler(&app, &roles, &spec).await;
    step_metadata_security_scheme_is_enforced(&app, &roles, &spec).await;
    step_description_does_not_claim_item_verbs_unimplemented(&spec);
}
