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
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({
            "data": {
                "type": "properties",
                "attributes": {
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
                }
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
