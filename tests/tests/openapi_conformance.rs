//! Contract-conformance coverage: the generated `OpenAPI` spec is the source of
//! truth, and these tests assert the *live* handlers behave the way the spec
//! advertises. The point is drift detection — if a handler gains or loses a
//! verb, a required attribute, an enum value, or an auth requirement without the
//! spec following suit (or vice-versa), one of these tests fails.
//!
//! Flow mirrors the product lifecycle:
//!   1. spawn an app and import `examples/homes.yaml`
//!   2. fetch `/openapi.json?registry=true` (the contract)
//!   3. sign up one client per role (public / user / agent / admin)
//!   4. exercise `/v1/{resource}` and `/v1/metadata/*` and compare to the spec
//!
//! Structure: every test is arrange / act / assert.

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

use reqwest::Method;
use serde_json::{Map, Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

/// One client per role plus the ids we need to satisfy ownership checks.
struct Roles {
    public: reqwest::Client,
    user: reqwest::Client,
    agent: reqwest::Client,
    agent_id: Uuid,
    admin: reqwest::Client,
}

fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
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

/// Spawn an app, import the homes registry, create the four role clients, and
/// fetch the registry-flavored spec. Returns everything the tests below need.
async fn fixture() -> (TestApp, Roles, Value) {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;

    let (user, _user_id) = app
        .signup_with_role(
            "Reg User",
            &format!("user-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
            None,
        )
        .await;
    let (agent, agent_id) = app
        .signup_with_role(
            "Agent",
            &format!("agent-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
            Some("agent"),
        )
        .await;
    let (admin, _admin_id) = app
        .signup_with_role(
            "Admin",
            &format!("admin-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
            Some("admin"),
        )
        .await;

    // The spec is unauthenticated; `?registry=true` opts the metadata paths in.
    let spec: Value = reqwest::Client::new()
        .get(app.url("/openapi.json?registry=true"))
        .send()
        .await
        .expect("openapi.json?registry=true request")
        .json()
        .await
        .expect("openapi.json body");

    let roles = Roles {
        public: reqwest::Client::new(),
        user,
        agent,
        agent_id,
        admin,
    };
    (app, roles, spec)
}

/// A complete, valid `properties` attribute set owned by the agent. Tests clone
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

/// POST a valid property as the agent and return its id.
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

// ---------------------------------------------------------------------------
// handler -> spec parity (the drift catcher)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn item_path_documents_every_routed_verb() {
    // Arrange: a real, agent-owned property so item-path verbs hit a live row
    // (GET/PUT/PATCH -> 200, DELETE -> 204) rather than a record-not-found 404,
    // keeping "is this route wired?" unambiguous.
    let (app, roles, spec) = fixture().await;
    let id = create_property(&app, &roles).await;
    let item = app.url(&format!("/v1/properties/{id}"));
    let full = json!({
        "data": { "type": "properties", "attributes": valid_property_attrs(roles.agent_id) }
    });
    let patch = json!({
        "data": { "type": "properties", "attributes": { "title": "Conformance Patched" } }
    });

    // Act: probe each verb the item route can carry. Order matters — DELETE last.
    let probes = [
        ("get", roles.agent.get(&item).send().await),
        ("patch", roles.agent.patch(&item).json(&patch).send().await),
        ("put", roles.agent.put(&item).json(&full).send().await),
        ("delete", roles.agent.delete(&item).send().await),
    ];

    // Assert: any verb the router actually serves (status != 405) MUST be
    // documented on the spec's item path. This fails the moment a handler is
    // added without updating the generator.
    #[allow(clippy::literal_string_with_formatting_args)] // URL path template, not a format string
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

#[tokio::test]
async fn collection_path_documents_routed_verbs() {
    // Arrange.
    let (app, roles, spec) = fixture().await;
    let collection = app.url("/v1/properties");

    // Act: GET (list) and POST (create) are the collection verbs.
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

    // Assert: both are routed and both are documented.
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

// ---------------------------------------------------------------------------
// spec -> handler parity
// ---------------------------------------------------------------------------

#[tokio::test]
async fn every_documented_resource_route_is_served() {
    // Arrange: gather all data-plane collection operations the spec advertises.
    // Skip `{id}` items (a record-not-found 404 is indistinguishable from a
    // route-missing 404 by status alone) and `/import` (needs a query+CSV body);
    // both are covered by the parity test above and the metadata suite.
    let (app, roles, spec) = fixture().await;
    let paths = spec["paths"].as_object().expect("paths object");

    // Act + Assert: a documented route must answer with something other than a
    // route/method miss when called by an authorized client.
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

// ---------------------------------------------------------------------------
// request-schema conformance: required + enum
// ---------------------------------------------------------------------------

/// The `data.attributes` object schema from the properties create operation.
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

#[tokio::test]
async fn spec_required_attributes_are_enforced() {
    // Arrange: read the required list straight from the spec.
    let (app, roles, spec) = fixture().await;
    let required: Vec<String> = create_attributes_schema(&spec)["required"]
        .as_array()
        .expect("required array")
        .iter()
        .map(|v| v.as_str().expect("required name").to_owned())
        .collect();
    assert!(
        !required.is_empty(),
        "properties should declare required attributes"
    );

    // Act + Assert: for each spec-required attribute, a create that omits *only*
    // that key must be rejected 422 with an error pointing at the field. If the
    // handler stops enforcing something the spec still lists, this fails.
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

#[tokio::test]
async fn spec_enum_values_match_handler() {
    // Arrange: read the documented enum for property_type.
    let (app, roles, spec) = fixture().await;
    let enum_values: Vec<String> =
        create_attributes_schema(&spec)["properties"]["property_type"]["enum"]
            .as_array()
            .expect("property_type enum array")
            .iter()
            .map(|v| v.as_str().expect("enum string").to_owned())
            .collect();
    assert!(
        !enum_values.is_empty(),
        "property_type should have enum values"
    );

    // Act + Assert (negative): a value outside the documented enum is rejected.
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

    // Act + Assert (positive): every documented enum value is actually accepted.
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

// ---------------------------------------------------------------------------
// security conformance: BearerAuth on metadata
// ---------------------------------------------------------------------------

#[tokio::test]
async fn metadata_security_scheme_is_enforced() {
    // Arrange: confirm the spec advertises BearerAuth on a metadata op...
    let (app, roles, spec) = fixture().await;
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

    // Act + Assert: ...and the handler enforces exactly that contract.
    let path = app.url("/v1/metadata/resources");
    let anon = roles.public.get(&path).send().await.expect("anon metadata");
    assert_eq!(anon.status(), 401, "anonymous metadata read is 401");

    let non_admin = roles.user.get(&path).send().await.expect("user metadata");
    assert_eq!(non_admin.status(), 403, "non-admin metadata read is 403");

    let admin = roles.admin.get(&path).send().await.expect("admin metadata");
    assert_eq!(admin.status(), 200, "admin metadata read is 200");
}

// ---------------------------------------------------------------------------
// description accuracy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn description_does_not_claim_item_verbs_unimplemented() {
    // Arrange.
    let (_app, _roles, spec) = fixture().await;

    // Act.
    let description = spec["info"]["description"]
        .as_str()
        .expect("info.description present")
        .to_ascii_lowercase();

    // Assert: now that PUT/PATCH/DELETE on items are implemented, the spec must
    // not still advertise them as missing.
    assert!(
        !description.contains("patch/delete"),
        "info.description still claims PATCH/DELETE are unimplemented: {description}"
    );
}
