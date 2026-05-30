//! End-to-end coverage for the `examples/homes.yaml` registry: import the
//! YAML into a fresh database, create one user per role, and exercise GET +
//! POST `/v1/{resource}` from each role.
//!
//! Layout is intentionally one file per HTTP verb-cluster so adding
//! PATCH/DELETE coverage later is just appending another section.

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

use serde_json::{Value, json};
use snaapi_integration_tests::TestApp;
use uuid::Uuid;

/// Three clients pointed at the same app: one anonymous, one signed in with
/// the default `user` role, one signed in then promoted to `agent`.
struct Roles {
    public: reqwest::Client,
    user: reqwest::Client,
    user_id: Uuid,
    agent: reqwest::Client,
    agent_id: Uuid,
}

fn homes_yaml_path() -> PathBuf {
    // `CARGO_MANIFEST_DIR` is `<repo>/tests`; the example lives one level up.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

fn cookie_client() -> reqwest::Client {
    reqwest::Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("build reqwest client")
}

/// Spin up an app, import `homes.yaml`, and create one user per role.
async fn setup() -> (TestApp, Roles) {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;

    let user_client = cookie_client();
    let user_id = app
        .signup(
            &user_client,
            "Regular User",
            &format!("user-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;

    let agent_client = cookie_client();
    let agent_id = app
        .signup(
            &agent_client,
            "Agent Smith",
            &format!("agent-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;
    app.set_role(agent_id, "agent").await;

    let roles = Roles {
        public: reqwest::Client::new(),
        user: user_client,
        user_id,
        agent: agent_client,
        agent_id,
    };
    (app, roles)
}

/// POST a minimally valid property as the agent and return the new id.
async fn create_property(app: &TestApp, roles: &Roles) -> Uuid {
    create_property_with(app, roles, json!({})).await
}

/// Same as `create_property` but lets a test override individual attributes
/// for varied seeding (different prices, titles, statuses, …).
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
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": attributes,
            }
        }))
        .send()
        .await
        .expect("agent create property");
    assert_eq!(
        response.status(),
        201,
        "agent should be able to create properties: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("create-property json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("response carries property id")
}

// ---------------------------------------------------------------------------
// GET coverage
// ---------------------------------------------------------------------------

#[tokio::test]
async fn get_properties_allows_user_and_agent_but_rejects_anonymous() {
    let (app, roles) = setup().await;

    // Public read isn't enabled at the resource level (no `allowAnonymousAccess`
    // in the YAML), so unauthenticated callers hit the middleware's 401 path
    // before any per-role permission lookup runs.
    let anon = roles
        .public
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("public list properties");
    assert_eq!(anon.status(), 401);
    let body: Value = anon.json().await.expect("anon body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));

    for (label, client) in [("user", &roles.user), ("agent", &roles.agent)] {
        let response = client
            .get(app.url("/v1/properties"))
            .send()
            .await
            .unwrap_or_else(|_| panic!("{label} list properties"));
        assert_eq!(response.status(), 200, "{label} should read properties");
        let body: Value = response.json().await.expect("list json");
        assert!(body["data"].is_array(), "{label} response.data is an array");
    }
}

#[tokio::test]
async fn get_property_by_id_returns_allowed_fields() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("user show property");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");
    assert_eq!(body["data"]["type"], json!("properties"));
    assert_eq!(body["data"]["attributes"]["title"], json!("Sunny 3BR"));
    // `listed_by` is in the `user` role's read field list, so it must come
    // back; if the projection regresses, this assertion catches it.
    assert_eq!(
        body["data"]["attributes"]["listed_by"].as_str(),
        Some(roles.agent_id.to_string().as_str())
    );
}

#[tokio::test]
async fn get_favorites_is_user_only() {
    let (app, roles) = setup().await;

    let user_response = roles
        .user
        .get(app.url("/v1/favorites"))
        .send()
        .await
        .expect("user list favorites");
    assert_eq!(user_response.status(), 200, "user can read own favorites");

    // No `agent` permission row exists for favorites read; pick_permission
    // returns None and the middleware emits 403.
    let agent_response = roles
        .agent
        .get(app.url("/v1/favorites"))
        .send()
        .await
        .expect("agent list favorites");
    assert_eq!(agent_response.status(), 403);
    let body: Value = agent_response.json().await.expect("agent body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));

    let anon_response = roles
        .public
        .get(app.url("/v1/favorites"))
        .send()
        .await
        .expect("public list favorites");
    assert_eq!(anon_response.status(), 401);
}

#[tokio::test]
async fn get_unknown_resource_is_404() {
    let (app, roles) = setup().await;
    let response = roles
        .user
        .get(app.url("/v1/not-a-real-resource"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("NOT_FOUND"));
}

// ---------------------------------------------------------------------------
// POST coverage
// ---------------------------------------------------------------------------

/// Consume a JSON:API error response, assert its envelope is spec-compliant
/// (<https://jsonapi.org/format/#errors>), and return the parsed body for
/// case-specific assertions. Checks: vnd.api+json content type, expected HTTP
/// status, no `data` member, a non-empty `errors` array whose entries carry
/// the structural members we standardize on (`status`, `title`, `code`, and —
/// where present — a `source.pointer` that's a valid RFC 6901 JSON Pointer).
async fn assert_json_api_error(response: reqwest::Response, expected_status: u16) -> Value {
    assert_eq!(
        response.status().as_u16(),
        expected_status,
        "unexpected HTTP status",
    );
    let ct = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body: Value = response.json().await.expect("json body");
    assert!(
        ct.starts_with("application/vnd.api+json"),
        "Content-Type must be vnd.api+json, got {ct:?} body={body}"
    );
    assert!(
        body.get("data").is_none(),
        "JSON:API error doc must not include `data`: {body}"
    );
    let errors = body["errors"]
        .as_array()
        .unwrap_or_else(|| panic!("`errors` must be an array: {body}"));
    assert!(!errors.is_empty(), "errors array must not be empty: {body}");
    let status_str = expected_status.to_string();
    for err in errors {
        assert_eq!(
            err["status"].as_str(),
            Some(status_str.as_str()),
            "error.status mirrors HTTP status: {err}"
        );
        assert!(
            err["title"].is_string(),
            "error.title must be a string: {err}"
        );
        assert!(
            err["code"].is_string(),
            "error.code must be a string: {err}"
        );
        if let Some(source) = err.get("source") {
            if let Some(pointer) = source.get("pointer").and_then(Value::as_str) {
                assert!(
                    pointer.is_empty() || pointer.starts_with('/'),
                    "source.pointer must be an RFC 6901 JSON Pointer (got {pointer:?})"
                );
            }
        }
    }
    body
}

#[tokio::test]
async fn post_properties_is_agent_only() {
    let (app, roles) = setup().await;

    let _id = create_property(&app, &roles).await;

    let user_response = roles
        .user
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "title": "Nope", "price": 1, "bedrooms": 1,
                                "bathrooms": 1, "property_type": "condo",
                                "status": "active", "address": "1", "city": "X",
                                "state": "TX", "zip_code": "00000" }
            }
        }))
        .send()
        .await
        .expect("user create property");
    assert_eq!(user_response.status(), 403, "user has no create perm");
    let body: Value = user_response.json().await.expect("user body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));

    let anon_response = roles
        .public
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": { "type": "properties", "attributes": {} } }))
        .send()
        .await
        .expect("public create property");
    assert_eq!(anon_response.status(), 401);
}

#[tokio::test]
async fn post_properties_rejects_invalid_enum_value() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "Bad enum",
                    "price": 1,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "spaceship",
                    "status": "active",
                    "address": "1",
                    "city": "X",
                    "state": "TX",
                    "zip_code": "00000",
                }
            }
        }))
        .send()
        .await
        .expect("agent create with bad enum");
    assert_eq!(response.status(), 422, "invalid enum value → 422");
    let body: Value = response.json().await.expect("validation body");
    let errors = body["errors"].as_array().expect("errors array");
    assert!(
        errors.iter().any(|e| e["source"]["pointer"]
            .as_str()
            .is_some_and(|p| p.ends_with("/property_type"))),
        "validation should flag `property_type`: {body}"
    );
}

#[tokio::test]
async fn post_type_mismatch_returns_409() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": { "type": "favorites", "attributes": {} }
        }))
        .send()
        .await
        .expect("type-mismatch post");
    assert_eq!(response.status(), 409);
    let body: Value = response.json().await.expect("json body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("TYPE_MISMATCH"));
}

#[tokio::test]
async fn post_data_with_only_unknown_keys_fails() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": { "this": "that" } }))
        .send()
        .await
        .expect("agent post `data: { this: that }`");
    let body = assert_json_api_error(response, 422).await;
    let errors = body["errors"].as_array().expect("errors array");

    // Envelope-level: `this` is not a JSON:API member of `data`.
    let envelope_err = errors
        .iter()
        .find(|e| e["source"]["pointer"].as_str() == Some("/data/this"))
        .unwrap_or_else(|| panic!("/data/this error missing: {body}"));
    assert_eq!(envelope_err["code"].as_str(), Some("unknown_field"));
    assert!(
        envelope_err["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("this"),
        "envelope error.detail should mention the key: {envelope_err}"
    );

    // Field-level: required attributes (no YAML `defaultValue`) are flagged.
    let required_pointers: Vec<&str> = errors
        .iter()
        .filter(|e| e["code"].as_str() == Some("required"))
        .filter_map(|e| e["source"]["pointer"].as_str())
        .collect();
    for expected in [
        "/data/attributes/title",
        "/data/attributes/price",
        "/data/attributes/bedrooms",
        "/data/attributes/bathrooms",
        "/data/attributes/property_type",
        "/data/attributes/address",
        "/data/attributes/city",
        "/data/attributes/state",
        "/data/attributes/zip_code",
    ] {
        assert!(
            required_pointers.contains(&expected),
            "expected required error at {expected}, body was {body}"
        );
    }
    // `status` is required but declares `defaultValue: active`, so it must NOT
    // be flagged — the YAML default fills it in.
    assert!(
        !required_pointers.contains(&"/data/attributes/status"),
        "status has defaultValue and should not be flagged required: {body}"
    );
}

#[tokio::test]
async fn post_accepts_jsonapi_standard_envelope_members() {
    let (app, roles) = setup().await;

    // `id`, `lid`, `relationships`, `links`, `meta` are all JSON:API standard
    // members of a resource object. We don't process them yet, but they MUST
    // NOT be flagged as unknown envelope keys.
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "lid": "client-generated-temp-id",
                "relationships": {},
                "links": {},
                "meta": { "source": "csv-import" },
                "attributes": {
                    "title": "JSON:API spec ride-along",
                    "price": 1,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "house",
                    "status": "active",
                    "address": "1",
                    "city": "X",
                    "state": "TX",
                    "zip_code": "00000",
                    "listed_by": roles.agent_id.to_string(),
                }
            }
        }))
        .send()
        .await
        .expect("agent post with JSON:API standard members");
    let status = response.status();
    let body: Value = response.json().await.expect("body");
    assert_eq!(
        status, 201,
        "JSON:API standard envelope members must be accepted: {body}"
    );
}

#[tokio::test]
async fn post_missing_envelope_data_returns_field_error() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({}))
        .send()
        .await
        .expect("agent post empty body");
    let body = assert_json_api_error(response, 422).await;
    let err = &body["errors"][0];
    assert_eq!(err["code"].as_str(), Some("missing_field"));
    assert_eq!(err["source"]["pointer"].as_str(), Some("/data"));
}

#[tokio::test]
async fn post_wrong_type_on_data_returns_field_pointer() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": "not-an-object" }))
        .send()
        .await
        .expect("agent post bad data type");
    let body = assert_json_api_error(response, 422).await;
    let err = &body["errors"][0];
    assert_eq!(err["code"].as_str(), Some("invalid_type"));
    assert_eq!(err["source"]["pointer"].as_str(), Some("/data"));
}

#[tokio::test]
async fn post_wrong_type_on_nested_field_returns_nested_pointer() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": { "type": "properties", "attributes": 42 }
        }))
        .send()
        .await
        .expect("agent post bad attributes type");
    let body = assert_json_api_error(response, 422).await;
    let err = &body["errors"][0];
    assert_eq!(err["code"].as_str(), Some("invalid_type"));
    assert_eq!(err["source"]["pointer"].as_str(), Some("/data/attributes"));
}

#[tokio::test]
async fn post_malformed_json_stays_400_with_no_pointer() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("{not json")
        .send()
        .await
        .expect("agent post malformed json");
    let body = assert_json_api_error(response, 400).await;
    let err = &body["errors"][0];
    assert_eq!(err["code"].as_str(), Some("invalid_json"));
    assert!(
        err.get("source").is_none() || err["source"].is_null(),
        "syntax errors have no field pointer: {body}"
    );
}

#[tokio::test]
async fn post_properties_enforces_declared_min_length() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "ab",
                    "price": 1,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "house",
                    "status": "active",
                    "address": "1",
                    "city": "X",
                    "state": "TX",
                    "zip_code": "00000",
                }
            }
        }))
        .send()
        .await
        .expect("agent create with short title");
    assert_eq!(response.status(), 422, "minLength violation → 422");
    let body: Value = response.json().await.expect("validation body");
    let errors = body["errors"].as_array().expect("errors array");
    let title_err = errors
        .iter()
        .find(|e| e["source"]["pointer"].as_str() == Some("/data/attributes/title"))
        .unwrap_or_else(|| panic!("title error missing in {body}"));
    assert_eq!(title_err["code"].as_str(), Some("min_length"));
}

#[tokio::test]
async fn post_properties_enforces_declared_integer() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "Fine title",
                    "price": 1,
                    "bedrooms": 2.5,
                    "bathrooms": 1,
                    "property_type": "house",
                    "status": "active",
                    "address": "1",
                    "city": "X",
                    "state": "TX",
                    "zip_code": "00000",
                }
            }
        }))
        .send()
        .await
        .expect("agent create with fractional bedrooms");
    assert_eq!(response.status(), 422, "integer violation → 422");
    let body: Value = response.json().await.expect("validation body");
    let errors = body["errors"].as_array().expect("errors array");
    let beds_err = errors
        .iter()
        .find(|e| e["source"]["pointer"].as_str() == Some("/data/attributes/bedrooms"))
        .unwrap_or_else(|| panic!("bedrooms error missing in {body}"));
    assert_eq!(beds_err["code"].as_str(), Some("not_integer"));
}

#[tokio::test]
async fn post_properties_rejects_literal_data_attribute() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "Smuggler",
                    "price": 1,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "house",
                    "status": "active",
                    "address": "1",
                    "city": "X",
                    "state": "TX",
                    "zip_code": "00000",
                    "data": { "anything": "goes" },
                }
            }
        }))
        .send()
        .await
        .expect("agent create with extra data attr");
    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.expect("validation body");
    let errors = body["errors"].as_array().expect("errors array");
    let data_err = errors
        .iter()
        .find(|e| e["source"]["pointer"].as_str() == Some("/data/attributes/data"))
        .unwrap_or_else(|| panic!("data error missing in {body}"));
    assert_eq!(data_err["code"].as_str(), Some("unknown_field"));
}

#[tokio::test]
async fn post_properties_aggregates_multiple_field_errors() {
    let (app, roles) = setup().await;

    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "ab",
                    "price": 1,
                    "bedrooms": 2.5,
                    "bathrooms": 1,
                    "property_type": "house",
                    "status": "active",
                    "address": "1",
                    "city": "X",
                    "state": "TX",
                    "zip_code": "00000",
                }
            }
        }))
        .send()
        .await
        .expect("agent create with two errors");
    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.expect("validation body");
    let errors = body["errors"].as_array().expect("errors array");
    let pointers: Vec<&str> = errors
        .iter()
        .filter_map(|e| e["source"]["pointer"].as_str())
        .collect();
    assert!(
        pointers.contains(&"/data/attributes/title"),
        "expected title error in {body}"
    );
    assert!(
        pointers.contains(&"/data/attributes/bedrooms"),
        "expected bedrooms error in {body}"
    );
}

#[tokio::test]
async fn post_properties_response_flattens_data_jsonb() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .agent
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("fetch created property");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");
    let attrs = body["data"]["attributes"]
        .as_object()
        .expect("attributes is an object");
    assert!(
        attrs.get("data").is_none(),
        "response must not surface the `data` JSONB column as an attribute: {body}"
    );
    assert_eq!(attrs.get("title"), Some(&json!("Sunny 3BR")));
}

#[tokio::test]
async fn post_favorites_is_user_only() {
    let (app, roles) = setup().await;
    let property_id = create_property(&app, &roles).await;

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
    assert_eq!(
        response.status(),
        201,
        "user should be able to favorite a property: {:?}",
        response.text().await.ok()
    );

    let agent_response = roles
        .agent
        .post(app.url("/v1/favorites"))
        .json(&json!({
            "data": {
                "type": "favorites",
                "attributes": {
                    "property_id": property_id.to_string(),
                    "user_id": roles.agent_id.to_string(),
                }
            }
        }))
        .send()
        .await
        .expect("agent create favorite");
    assert_eq!(agent_response.status(), 403, "agent has no favorites perm");
    let body: Value = agent_response.json().await.expect("agent body");
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));
}

// ---------------------------------------------------------------------------
// GET list query: fields / sort / pagination / filters
// ---------------------------------------------------------------------------

/// Seed three properties with predictable, sort-distinct titles and prices
/// so the list-query tests can assert ordering and filter behavior.
async fn seed_three(app: &TestApp, roles: &Roles) {
    create_property_with(
        app,
        roles,
        json!({ "title": "Aardvark Ave", "price": 500_000, "status": "active" }),
    )
    .await;
    create_property_with(
        app,
        roles,
        json!({ "title": "Birch Bungalow", "price": 750_000, "status": "pending" }),
    )
    .await;
    create_property_with(
        app,
        roles,
        json!({ "title": "Cedar Cottage", "price": 900_000, "status": "active" }),
    )
    .await;
}

#[tokio::test]
async fn get_properties_fields_param_limits_attributes() {
    let (app, roles) = setup().await;
    let _id = create_property(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?fields=title,price"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let item = &body["data"][0];

    // Envelope members are always emitted regardless of `fields=`.
    assert_eq!(item["type"], json!("properties"));
    assert!(item["id"].is_string(), "id always present: {item}");

    let attrs = item["attributes"]
        .as_object()
        .unwrap_or_else(|| panic!("attributes is an object: {item}"));

    // Only the requested user-defined attributes — plus the framework-managed
    // timestamps — should appear.
    assert!(attrs.contains_key("title"), "title kept: {attrs:?}");
    assert!(attrs.contains_key("price"), "price kept: {attrs:?}");
    assert!(
        attrs.contains_key("created_at"),
        "created_at always emitted: {attrs:?}"
    );
    assert!(
        attrs.contains_key("updated_at"),
        "updated_at always emitted: {attrs:?}"
    );
    assert!(
        !attrs.contains_key("bedrooms"),
        "bedrooms filtered: {attrs:?}"
    );
    assert!(!attrs.contains_key("city"), "city filtered: {attrs:?}");
    assert!(!attrs.contains_key("status"), "status filtered: {attrs:?}");
}

#[tokio::test]
async fn get_properties_fields_unknown_field_returns_400() {
    let (app, roles) = setup().await;

    let response = roles
        .user
        .get(app.url("/v1/properties?fields=ssn"))
        .send()
        .await
        .expect("user list properties");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNKNOWN_FIELD"));
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("fields")
    );
    let detail = body["errors"][0]["detail"]
        .as_str()
        .unwrap_or_else(|| panic!("detail is a string: {body}"));
    assert!(detail.contains("ssn"), "detail names the field: {detail}");
}

#[tokio::test]
async fn get_properties_sort_ascending_orders_by_field() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?_sort=price"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let prices: Vec<i64> = body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("data is array: {body}"))
        .iter()
        .map(|row| row["attributes"]["price"].as_i64().unwrap_or_default())
        .collect();
    assert_eq!(prices, vec![500_000, 750_000, 900_000]);
}

#[tokio::test]
async fn get_properties_sort_descending_orders_by_field() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?_sort=-price"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let prices: Vec<i64> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["attributes"]["price"].as_i64().unwrap_or_default())
        .collect();
    assert_eq!(prices, vec![900_000, 750_000, 500_000]);
}

#[tokio::test]
async fn get_properties_sort_non_sortable_field_returns_400() {
    let (app, roles) = setup().await;

    // `address` is `sortable: false` in examples/homes.yaml.
    let response = roles
        .user
        .get(app.url("/v1/properties?_sort=address"))
        .send()
        .await
        .expect("user list properties");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("FIELD_NOT_SORTABLE")
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("_sort")
    );
}

#[tokio::test]
async fn get_properties_sort_unknown_field_returns_400() {
    let (app, roles) = setup().await;

    let response = roles
        .user
        .get(app.url("/v1/properties?_sort=nope"))
        .send()
        .await
        .expect("user list properties");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNKNOWN_FIELD"));
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("_sort")
    );
}

#[tokio::test]
async fn get_properties_limit_default_returns_all_seeded() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    // No `_limit`: the default (100) comfortably covers the three rows.
    let response = roles
        .user
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(3));
}

#[tokio::test]
async fn get_properties_limit_applies() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?_limit=2"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(2));
}

#[tokio::test]
async fn get_properties_limit_clamps_silently_above_max() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    // 5000 clamps to 1000 (the documented max). The smoke check is that we
    // get 200 rather than 400 — exhaustive verification of the clamp would
    // require seeding 1001+ rows.
    let response = roles
        .user
        .get(app.url("/v1/properties?_limit=5000"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn get_properties_offset_skips_rows() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?_sort=title&_offset=1&_limit=10"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let titles: Vec<&str> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["attributes"]["title"].as_str().unwrap_or_default())
        .collect();
    // Sorted asc by title: ["Aardvark Ave", "Birch Bungalow", "Cedar Cottage"].
    // Skipping the first leaves the latter two.
    assert_eq!(titles, vec!["Birch Bungalow", "Cedar Cottage"]);
}

#[tokio::test]
async fn get_properties_filter_eq_matches() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?status__eq=active"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let statuses: Vec<&str> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["attributes"]["status"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(statuses.len(), 2, "two active seeds match: {body}");
    assert!(statuses.iter().all(|s| *s == "active"));
}

#[tokio::test]
async fn get_properties_filter_gte_matches_numbers() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?price__gte=750000&_sort=price"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let prices: Vec<i64> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["attributes"]["price"].as_i64().unwrap_or_default())
        .collect();
    assert_eq!(prices, vec![750_000, 900_000]);
}

#[tokio::test]
async fn get_properties_filter_ilike_works_on_searchable_field() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    // `title` is `searchable: true`; `%birch%` matches "Birch Bungalow".
    let response = roles
        .user
        .get(app.url("/v1/properties?title__ilike=%25birch%25"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    let titles: Vec<&str> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["attributes"]["title"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(titles, vec!["Birch Bungalow"]);
}

/// Three properties with predictable, distinct, mixed-case addresses so the
/// text-search tests can pin down both case-sensitivity (`like` vs `ilike`)
/// and the substring/prefix/suffix split (`contains`/`starts_with`/`ends_with`).
async fn seed_three_addresses(app: &TestApp, roles: &Roles) {
    create_property_with(
        app,
        roles,
        json!({ "title": "Aaa", "address": "456 MAIN St" }),
    )
    .await;
    create_property_with(
        app,
        roles,
        json!({ "title": "Bbb", "address": "789 main Blvd" }),
    )
    .await;
    create_property_with(
        app,
        roles,
        json!({ "title": "Ccc", "address": "101 Oak Ave" }),
    )
    .await;
}

/// Pull the `title` attribute off every row in a list response, in the order
/// the server returned them.
fn titles_of(body: &Value) -> Vec<&str> {
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["attributes"]["title"].as_str().unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn get_properties_filter_ilike_on_address_matches_case_insensitively() {
    let (app, roles) = setup().await;
    seed_three_addresses(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?address__ilike=%25main%25&_sort=title"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(titles_of(&body), vec!["Aaa", "Bbb"]);
}

#[tokio::test]
async fn get_properties_filter_like_on_address_is_case_sensitive() {
    let (app, roles) = setup().await;
    seed_three_addresses(&app, &roles).await;

    // `like` is case-sensitive — only the lowercase `main` should match.
    let response = roles
        .user
        .get(app.url("/v1/properties?address__like=%25main%25&_sort=title"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(titles_of(&body), vec!["Bbb"]);
}

#[tokio::test]
async fn get_properties_filter_contains_matches_case_insensitively() {
    let (app, roles) = setup().await;
    seed_three_addresses(&app, &roles).await;

    // The user sends a plain literal — no `%` wildcards, no URL-encoded `%25`.
    let response = roles
        .user
        .get(app.url("/v1/properties?address__contains=main&_sort=title"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(titles_of(&body), vec!["Aaa", "Bbb"]);
}

#[tokio::test]
async fn get_properties_filter_starts_with_anchors_at_start() {
    let (app, roles) = setup().await;
    seed_three_addresses(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?address__starts_with=456"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(titles_of(&body), vec!["Aaa"]);
}

#[tokio::test]
async fn get_properties_filter_ends_with_anchors_at_end() {
    let (app, roles) = setup().await;
    seed_three_addresses(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?address__ends_with=Ave"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(titles_of(&body), vec!["Ccc"]);
}

#[tokio::test]
async fn get_properties_filter_contains_escapes_wildcards() {
    let (app, roles) = setup().await;
    // Both addresses share the `50` prefix, but only one contains a literal
    // `%`. The escape proof: `?address__contains=50%25` (URL-encoded literal
    // `%`) must match only the "50% off" row — not "50X off". Without the
    // escape in `build_filter_value`, the `%` would degenerate into a
    // wildcard and both would match.
    create_property_with(
        &app,
        &roles,
        json!({ "title": "Discount", "address": "50% off Main" }),
    )
    .await;
    create_property_with(
        &app,
        &roles,
        json!({ "title": "Other", "address": "50X off Main" }),
    )
    .await;

    let response = roles
        .user
        .get(app.url("/v1/properties?address__contains=50%25&_sort=title"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(
        titles_of(&body),
        vec!["Discount"],
        "literal `%` must not act as a wildcard"
    );
}

#[tokio::test]
async fn get_properties_filter_contains_on_non_searchable_returns_400() {
    let (app, roles) = setup().await;

    // `status` is `searchable: false` — the contains/starts_with/ends_with
    // family must reject just like `like`/`ilike` do.
    let response = roles
        .user
        .get(app.url("/v1/properties?status__contains=active"))
        .send()
        .await
        .expect("user list properties");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("FIELD_NOT_SEARCHABLE")
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("status__contains")
    );
}

#[tokio::test]
async fn get_properties_filter_ilike_on_non_searchable_returns_400() {
    let (app, roles) = setup().await;

    // `status` is `searchable: false` — like/ilike must reject.
    let response = roles
        .user
        .get(app.url("/v1/properties?status__ilike=%25a%25"))
        .send()
        .await
        .expect("user list properties");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some("FIELD_NOT_SEARCHABLE")
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("status__ilike")
    );
}

#[tokio::test]
async fn get_properties_filter_unknown_operator_returns_400() {
    let (app, roles) = setup().await;

    let response = roles
        .user
        .get(app.url("/v1/properties?price__zzz=1"))
        .send()
        .await
        .expect("user list properties");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNKNOWN_OPERATOR"));
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("price__zzz")
    );
}

// ---------------------------------------------------------------------------
// GET list pagination meta
// ---------------------------------------------------------------------------

#[tokio::test]
async fn get_properties_meta_defaults() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(body["meta"]["limit"], json!(100));
    assert_eq!(body["meta"]["offset"], json!(0));
    assert_eq!(body["meta"]["total"], json!(3));
    assert_eq!(body["meta"]["pages"], json!(1));
    assert_eq!(body["meta"]["currentPage"], json!(1));
}

#[tokio::test]
async fn get_properties_meta_with_limit_and_offset() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    let response = roles
        .user
        .get(app.url("/v1/properties?_limit=2&_offset=2"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["meta"]["limit"], json!(2));
    assert_eq!(body["meta"]["offset"], json!(2));
    assert_eq!(body["meta"]["total"], json!(3));
    assert_eq!(body["meta"]["pages"], json!(2));
    assert_eq!(body["meta"]["currentPage"], json!(2));
}

#[tokio::test]
async fn get_properties_meta_total_respects_filters() {
    let (app, roles) = setup().await;
    seed_three(&app, &roles).await;

    // `?status__eq=active` matches two of the three seeds; `meta.total` must
    // reflect the filtered set, not the table-wide row count.
    let response = roles
        .user
        .get(app.url("/v1/properties?status__eq=active&_limit=1"))
        .send()
        .await
        .expect("user list properties");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("list json");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["meta"]["total"], json!(2));
    assert_eq!(body["meta"]["pages"], json!(2));
}

#[tokio::test]
async fn get_property_by_id_omits_pagination_meta() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .user
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("user show property");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("show json");
    assert!(
        body.get("meta").is_none(),
        "single-row response has no pagination meta: {body}"
    );
}

// ---------------------------------------------------------------------------
// PATCH coverage — partial update via `data || $2`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn patch_property_updates_only_provided_attributes() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    // Send just `title`; everything else (price, bedrooms, status, …) must
    // stay untouched. Verifies the PATCH semantics — partial merge, not full
    // replacement.
    let response = roles
        .agent
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "title": "Patched Title" },
            }
        }))
        .send()
        .await
        .expect("agent patch property");
    assert_eq!(
        response.status(),
        200,
        "patch must succeed: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("patch json");
    assert_eq!(body["data"]["attributes"]["title"], json!("Patched Title"));
    // price was 750_000 from `create_property`'s defaults — must survive
    // the partial merge.
    assert_eq!(body["data"]["attributes"]["price"], json!(750_000));
    assert_eq!(body["data"]["id"].as_str(), Some(id.to_string().as_str()));
}

#[tokio::test]
async fn put_property_replaces_attributes() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    // PUT must accept a complete attribute set and persist it. Compared to
    // PATCH, the test asserts the response carries the supplied values
    // verbatim — without claiming anything about whether absent fields are
    // wiped or kept (covered separately).
    let full = json!({
        "title": "Replaced Title",
        "price": 800_000,
        "bedrooms": 4,
        "bathrooms": 3,
        "property_type": "house",
        "status": "active",
        "address": "999 Replaced Ave",
        "city": "Austin",
        "state": "TX",
        "zip_code": "78702",
    });
    let response = roles
        .agent
        .put(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": { "type": "properties", "attributes": full },
        }))
        .send()
        .await
        .expect("agent put property");
    assert_eq!(
        response.status(),
        200,
        "put must succeed: {:?}",
        response.text().await.ok()
    );
    let body: Value = response.json().await.expect("put json");
    assert_eq!(body["data"]["attributes"]["title"], json!("Replaced Title"));
    assert_eq!(body["data"]["attributes"]["price"], json!(800_000));
    assert_eq!(
        body["data"]["attributes"]["address"],
        json!("999 Replaced Ave")
    );
}

// ---------------------------------------------------------------------------
// DELETE coverage — soft delete via `deleted_at = now()`
// ---------------------------------------------------------------------------

/// Spin up a second agent cookie client + id, distinct from `roles.agent`.
/// Used by the row-ownership tests where Agent A creates a listing and
/// Agent B must not be able to mutate it.
async fn make_second_agent(app: &TestApp) -> (reqwest::Client, Uuid) {
    let client = cookie_client();
    let id = app
        .signup(
            &client,
            "Agent Other",
            &format!("agent-{}@example.test", Uuid::new_v4()),
            "correct-horse-battery-staple",
        )
        .await;
    app.set_role(id, "agent").await;
    (client, id)
}

#[tokio::test]
async fn patch_property_type_mismatch_returns_409() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .agent
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "rabbits",
                "attributes": { "title": "x" },
            }
        }))
        .send()
        .await
        .expect("agent patch property");
    let body = assert_json_api_error(response, 409).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("TYPE_MISMATCH"));
}

#[tokio::test]
async fn patch_property_rejects_unknown_field() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    // `listed_by` is not in the agent's `update` field set (only the
    // `create` permission lists it). Attempts to overwrite it must be
    // refused as `unknown_field`.
    let response = roles
        .agent
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "listed_by": Uuid::new_v4().to_string() },
            }
        }))
        .send()
        .await
        .expect("agent patch property");
    let body = assert_json_api_error(response, 422).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("unknown_field"));
}

#[tokio::test]
async fn patch_property_rejects_invalid_enum_value() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .agent
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "status": "haunted" },
            }
        }))
        .send()
        .await
        .expect("agent patch property");
    let body = assert_json_api_error(response, 422).await;
    let codes: Vec<&str> = body["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["code"].as_str())
        .collect();
    assert!(codes.iter().any(|c| *c == "invalid_value"), "got {codes:?}");
}

#[tokio::test]
async fn patch_property_not_found_returns_404() {
    let (app, roles) = setup().await;
    let response = roles
        .agent
        .patch(app.url(&format!("/v1/properties/{}", Uuid::new_v4())))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "title": "doesnt matter" },
            }
        }))
        .send()
        .await
        .expect("agent patch unknown property");
    assert_json_api_error(response, 404).await;
}

#[tokio::test]
async fn patch_property_forbids_user_role() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .user
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "title": "no thanks" },
            }
        }))
        .send()
        .await
        .expect("user patch property");
    let body = assert_json_api_error(response, 403).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));
}

#[tokio::test]
async fn patch_property_rejects_anonymous() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .public
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "title": "no thanks" },
            }
        }))
        .send()
        .await
        .expect("anon patch property");
    let body = assert_json_api_error(response, 401).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));
}

#[tokio::test]
async fn patch_property_other_agents_listing_returns_404() {
    let (app, roles) = setup().await;
    // Agent A (from `setup`) lists the property.
    let id = create_property(&app, &roles).await;
    // Agent B is a second, unrelated agent.
    let (agent_b, _agent_b_id) = make_second_agent(&app).await;

    // The update permission carries `filters: [listed_by==claim:id]`, so the
    // handler must reject before mutating — 404 (not 403), to avoid leaking
    // that the row exists.
    let response = agent_b
        .patch(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": { "title": "hijack" },
            }
        }))
        .send()
        .await
        .expect("agent-b patch property");
    assert_json_api_error(response, 404).await;

    // Confirm the original wasn't touched.
    let after: Value = roles
        .agent
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("agent-a re-read")
        .json()
        .await
        .expect("get json");
    assert_eq!(after["data"]["attributes"]["title"], json!("Sunny 3BR"));
}

#[tokio::test]
async fn put_property_missing_required_returns_422() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    // PUT is a full replacement — leaving out `title` must fail, even though
    // PATCH-ing the same body would succeed.
    let response = roles
        .agent
        .put(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "price": 1,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "house",
                    "address": "1 A St",
                    "city": "Austin",
                    "state": "TX",
                    "zip_code": "78701",
                },
            }
        }))
        .send()
        .await
        .expect("agent put property");
    let body = assert_json_api_error(response, 422).await;
    let codes: Vec<&str> = body["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["code"].as_str())
        .collect();
    assert!(codes.iter().any(|c| *c == "required"), "got {codes:?}");
}

#[tokio::test]
async fn put_property_forbids_user_role() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .user
        .put(app.url(&format!("/v1/properties/{id}")))
        .json(&json!({
            "data": { "type": "properties", "attributes": {} },
        }))
        .send()
        .await
        .expect("user put property");
    let body = assert_json_api_error(response, 403).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));
}

#[tokio::test]
async fn put_property_not_found_returns_404() {
    let (app, roles) = setup().await;
    let response = roles
        .agent
        .put(app.url(&format!("/v1/properties/{}", Uuid::new_v4())))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
                    "title": "ghost",
                    "price": 1,
                    "bedrooms": 1,
                    "bathrooms": 1,
                    "property_type": "house",
                    "address": "1 A St",
                    "city": "Austin",
                    "state": "TX",
                    "zip_code": "78701",
                },
            }
        }))
        .send()
        .await
        .expect("agent put unknown property");
    assert_json_api_error(response, 404).await;
}

#[tokio::test]
async fn delete_property_soft_deletes_so_subsequent_get_is_404() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let delete_response = roles
        .agent
        .delete(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("agent delete property");
    assert_eq!(
        delete_response.status(),
        204,
        "delete returns 204 No Content"
    );
    assert!(
        delete_response
            .bytes()
            .await
            .map(|b| b.is_empty())
            .unwrap_or(false),
        "204 has no body"
    );

    // The row is soft-deleted; the GET layer filters on `deleted_at IS NULL`
    // and must surface it as missing.
    let get_response = roles
        .agent
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("agent show deleted property");
    assert_eq!(get_response.status(), 404);
}

#[tokio::test]
async fn delete_property_not_found_returns_404() {
    let (app, roles) = setup().await;
    let response = roles
        .agent
        .delete(app.url(&format!("/v1/properties/{}", Uuid::new_v4())))
        .send()
        .await
        .expect("agent delete unknown property");
    assert_json_api_error(response, 404).await;
}

#[tokio::test]
async fn delete_property_forbids_user_role() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .user
        .delete(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("user delete property");
    let body = assert_json_api_error(response, 403).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("FORBIDDEN"));
}

#[tokio::test]
async fn delete_property_rejects_anonymous() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;

    let response = roles
        .public
        .delete(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("anon delete property");
    let body = assert_json_api_error(response, 401).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some("UNAUTHENTICATED"));
}

#[tokio::test]
async fn delete_property_other_agents_listing_returns_404() {
    let (app, roles) = setup().await;
    let id = create_property(&app, &roles).await;
    let (agent_b, _agent_b_id) = make_second_agent(&app).await;

    let response = agent_b
        .delete(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("agent-b delete property");
    assert_json_api_error(response, 404).await;

    // The original owner can still see it — the soft-delete did NOT happen.
    let still_there = roles
        .agent
        .get(app.url(&format!("/v1/properties/{id}")))
        .send()
        .await
        .expect("agent-a re-read");
    assert_eq!(still_there.status(), 200);
}
