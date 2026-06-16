//! Coverage for the auto-generated `OpenAPI` spec endpoints (`/openapi.json` and
//! `/openapi.yaml`).
//!
//! The spec is derived from the registry tables (`resources`/`fields`/
//! `permissions`) so each test imports `examples/homes.yaml` and asserts the
//! resulting paths, schemas, and security against that fixture.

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

use serde_json::Value;
use snaapi_integration_tests::{SpawnOptions, TestApp};

fn homes_yaml_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/homes.yaml")
}

/// Spin up an app, import `homes.yaml`, and return the parsed `OpenAPI` JSON
/// together with the response status and content-type. One call returns
/// everything the assertions in this file need.
async fn fetch_spec(query: &str) -> SpecResponse {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;
    let url = if query.is_empty() {
        app.url("/openapi.json")
    } else {
        app.url(&format!("/openapi.json?{query}"))
    };
    let response = reqwest::Client::new()
        .get(url)
        .send()
        .await
        .expect("openapi.json request");
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .unwrap_or_default();
    let body: Value = response.json().await.expect("openapi.json body");
    SpecResponse {
        status,
        content_type,
        body,
    }
}

struct SpecResponse {
    status: reqwest::StatusCode,
    content_type: String,
    body: Value,
}

// ---------------------------------------------------------------------------
// Top-level shape and discovery
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openapi_json_returns_3_1_envelope_and_resource_paths() {
    let spec = fetch_spec("").await;
    let body = &spec.body;

    assert_eq!(spec.status, 200);
    assert!(
        spec.content_type.starts_with("application/json"),
        "expected JSON, got {:?}",
        spec.content_type
    );

    assert_eq!(body["openapi"].as_str(), Some("3.1.0"));
    assert!(body["info"].is_object(), "info object must be present");
    assert!(
        body["info"]["title"].as_str().is_some(),
        "info.title required"
    );
    assert!(
        body["info"]["version"].as_str().is_some(),
        "info.version required"
    );

    // Each imported resource gets a /v1/{name} path.
    let paths = &body["paths"];
    for resource in ["properties", "favorites", "users"] {
        assert!(
            paths[format!("/v1/{resource}")].is_object(),
            "expected /v1/{resource} path, paths keys = {:?}",
            paths.as_object().map(|m| m.keys().collect::<Vec<_>>())
        );
        assert!(
            paths[format!("/v1/{resource}/{{id}}")].is_object(),
            "expected /v1/{resource}/{{id}} path"
        );
    }
}

#[tokio::test]
async fn openapi_documents_auth_endpoints() {
    // The /api/auth surface is always mounted, so its hand-written paths
    // (crates/openapi/src/auth.rs) must always be in the served spec.
    let spec = fetch_spec("").await;
    let paths = &spec.body["paths"];

    assert!(
        paths["/api/auth/sign-up/email"]["post"].is_object(),
        "expected POST /api/auth/sign-up/email"
    );
    let create_key = &paths["/api/auth/api-key"]["post"];
    assert!(
        create_key["responses"]["201"].is_object(),
        "api-key create documents its 201"
    );
    assert!(
        create_key["responses"]["201"]["content"]["application/vnd.api+json"]["example"]["meta"]
            ["key"]
            .is_string(),
        "api-key create embeds an example with the plaintext key in meta"
    );
}

#[tokio::test]
async fn openapi_paths_reflect_per_resource_operations() {
    let spec = fetch_spec("").await;
    let body = &spec.body;
    let paths = &body["paths"];

    // properties: agent can create + import, so POST collection and import
    // path both exist; show is always present.
    assert!(paths["/v1/properties"]["get"].is_object());
    assert!(paths["/v1/properties"]["post"].is_object());
    assert!(paths["/v1/properties/import"]["post"].is_object());
    assert!(paths["/v1/properties/{id}"]["get"].is_object());

    // favorites: user can create but no import permission, so import path
    // is omitted.
    assert!(paths["/v1/favorites"]["post"].is_object());
    assert!(
        paths["/v1/favorites/import"].is_null(),
        "favorites has no import permission, /import path should be absent"
    );

    // users: read_only resource with no create/import permissions.
    assert!(paths["/v1/users"]["get"].is_object());
    assert!(
        paths["/v1/users"]["post"].is_null(),
        "users is read-only; POST must not appear"
    );
    assert!(
        paths["/v1/users/import"].is_null(),
        "users has no import permission"
    );
}

// ---------------------------------------------------------------------------
// Field-derived schemas
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openapi_attribute_schema_reflects_enum_and_required() {
    let spec = fetch_spec("").await;
    let body = &spec.body;

    // The create request body schema lives under
    // paths./v1/properties.post.requestBody.content.application/vnd.api+json.schema
    // — its `data.attributes` is the projected attributes object.
    let attributes = walk(
        body,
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
    .expect("attributes schema");

    // property_type is an enum with these four values.
    let property_type = &attributes["properties"]["property_type"];
    assert_eq!(property_type["type"].as_str(), Some("string"));
    let enum_values: Vec<&str> = property_type["enum"]
        .as_array()
        .expect("enum array")
        .iter()
        .map(|v| v.as_str().expect("enum string"))
        .collect();
    let mut sorted = enum_values.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, vec!["apartment", "condo", "house", "townhouse"]);

    // price is a number.
    assert_eq!(
        attributes["properties"]["price"]["type"].as_str(),
        Some("number")
    );

    // bedrooms has an `integer` declared validation rule -> integer type.
    assert_eq!(
        attributes["properties"]["bedrooms"]["type"].as_str(),
        Some("integer")
    );

    // title has a `minLength: 3` declared validation -> reflected in schema.
    assert_eq!(
        attributes["properties"]["title"]["type"].as_str(),
        Some("string")
    );
    assert_eq!(
        attributes["properties"]["title"]["minLength"].as_u64(),
        Some(3)
    );

    // listed_by is a relation -> uuid string.
    assert_eq!(
        attributes["properties"]["listed_by"]["type"].as_str(),
        Some("string")
    );
    assert_eq!(
        attributes["properties"]["listed_by"]["format"].as_str(),
        Some("uuid")
    );

    // Required list contains every `required: true` field from the YAML.
    let required: Vec<&str> = attributes["required"]
        .as_array()
        .expect("required array")
        .iter()
        .map(|v| v.as_str().expect("required string"))
        .collect();
    for expected in [
        "title",
        "price",
        "bedrooms",
        "bathrooms",
        "property_type",
        "address",
        "city",
        "state",
        "zip_code",
    ] {
        assert!(
            required.contains(&expected),
            "expected `{expected}` in required, got {required:?}"
        );
    }
    // status has a defaultValue -> not strictly required at creation time
    // even though the YAML marks it required. (We follow the same rule the
    // create handler uses in post.rs.)
    assert!(
        !required.contains(&"status"),
        "status has a default; it should be optional at create time"
    );
}

#[tokio::test]
async fn openapi_list_query_documents_filters_sort_and_pagination() {
    let spec = fetch_spec("").await;
    let body = &spec.body;

    let params = walk(body, &["paths", "/v1/properties", "get", "parameters"])
        .expect("list parameters")
        .as_array()
        .expect("parameters array");

    let names: Vec<&str> = params.iter().filter_map(|p| p["name"].as_str()).collect();

    for expected in ["_limit", "_offset", "_sort", "fields", "include"] {
        assert!(
            names.contains(&expected),
            "expected `{expected}` in query params, got {names:?}"
        );
    }

    // Per-field filter operators on a sortable+searchable string field
    // (`title`) — at least the comparison ops should appear.
    for op in ["price__eq", "price__gte", "price__lte"] {
        assert!(
            names.contains(&op),
            "expected filter param `{op}`, got {names:?}"
        );
    }

    // ilike/like + the semantic family only on searchable string fields.
    // `title` is searchable; `price` is not.
    for op in [
        "title__ilike",
        "title__contains",
        "title__starts_with",
        "title__ends_with",
    ] {
        assert!(names.contains(&op), "expected `{op}` in {names:?}");
    }
    for op in [
        "price__ilike",
        "price__contains",
        "price__starts_with",
        "price__ends_with",
    ] {
        assert!(
            !names.contains(&op),
            "text-search op `{op}` should not be on a non-searchable field"
        );
    }
}

#[tokio::test]
async fn openapi_list_response_documents_pagination_meta() {
    let spec = fetch_spec("").await;
    let body = &spec.body;

    let schema = walk(
        body,
        &[
            "paths",
            "/v1/properties",
            "get",
            "responses",
            "200",
            "content",
            "application/vnd.api+json",
            "schema",
        ],
    )
    .expect("list 200 response schema");

    let meta = schema
        .get("properties")
        .and_then(|p| p.get("meta"))
        .expect("response schema documents a `meta` property");

    let props = meta
        .get("properties")
        .and_then(Value::as_object)
        .expect("meta has a properties object");
    for key in ["limit", "offset", "total", "pages", "currentPage"] {
        let field = props
            .get(key)
            .unwrap_or_else(|| panic!("meta.{key} documented, got {props:?}"));
        assert_eq!(
            field["type"].as_str(),
            Some("integer"),
            "meta.{key} is an integer: {field}"
        );
    }
}

// ---------------------------------------------------------------------------
// Registry opt-in
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openapi_excludes_metadata_paths_by_default() {
    let spec = fetch_spec("").await;
    let body = &spec.body;
    let paths = body["paths"].as_object().expect("paths object");
    for key in paths.keys() {
        assert!(
            !key.starts_with("/v1/metadata"),
            "metadata path `{key}` should not appear without ?registry=true"
        );
    }
}

#[tokio::test]
async fn openapi_includes_metadata_paths_when_registry_true() {
    let spec = fetch_spec("registry=true").await;
    let body = &spec.body;
    let paths = &body["paths"];

    for expected in [
        "/v1/metadata/resources",
        "/v1/metadata/resources/{id}",
        "/v1/metadata/fields",
        "/v1/metadata/fields/{id}",
        "/v1/metadata/permissions",
        "/v1/metadata/permissions/{id}",
    ] {
        assert!(
            paths[expected].is_object(),
            "expected metadata path `{expected}` when registry=true"
        );
    }

    // Metadata endpoints require admin auth -> spec advertises BearerAuth.
    let security = &paths["/v1/metadata/resources"]["get"]["security"];
    let security_arr = security.as_array().expect("security array on metadata op");
    let any_bearer = security_arr
        .iter()
        .any(|requirement| requirement.get("BearerAuth").is_some());
    assert!(
        any_bearer,
        "metadata GET should advertise BearerAuth security, got {security:?}"
    );

    // The security scheme itself is declared under components.
    let schemes = &body["components"]["securitySchemes"];
    let bearer = &schemes["BearerAuth"];
    assert_eq!(bearer["type"].as_str(), Some("http"));
    assert_eq!(bearer["scheme"].as_str(), Some("bearer"));
}

#[tokio::test]
async fn openapi_metadata_paths_carry_typed_requests_and_responses() {
    // The registry paths (crates/openapi/src/metadata.rs) are well-typed: create
    // documents a flat-JSON request with an example, and responses carry JSON:API
    // schemas with embedded examples — the same shape the docs site renders.
    let spec = fetch_spec("registry=true").await;
    let paths = &spec.body["paths"];

    // Create: a plain-JSON request body with a schema and an embedded example.
    let create = &paths["/v1/metadata/resources"]["post"];
    let req = &create["requestBody"]["content"]["application/json"];
    assert_eq!(
        req["schema"]["required"][0].as_str(),
        Some("name"),
        "create request schema requires `name`"
    );
    assert!(
        req["example"]["name"].is_string(),
        "create request embeds a JSON example"
    );

    // Create response (201): a typed JSON:API document with an example.
    let created = &create["responses"]["201"]["content"]["application/vnd.api+json"];
    assert_eq!(
        created["example"]["data"]["type"].as_str(),
        Some("resources"),
        "201 example is a JSON:API resource object"
    );
    assert!(
        create["responses"]["403"].is_object(),
        "create documents the admin 403"
    );

    // List response (200): a collection example with the `data` array.
    let listed = &paths["/v1/metadata/fields"]["get"]["responses"]["200"]["content"]["application/vnd.api+json"];
    assert!(
        listed["example"]["data"].is_array(),
        "list 200 example carries a data array"
    );
}

// ---------------------------------------------------------------------------
// Surfaces unimplemented features
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openapi_documents_item_verbs_and_calls_out_unimplemented_features() {
    let spec = fetch_spec("registry=true").await;
    let body = &spec.body;
    let description = body["info"]["description"]
        .as_str()
        .expect("info.description present");
    // Webhook delivery and the `/ask` endpoint genuinely aren't wired up in
    // this build; the description must still call that out so consumers don't
    // assume they're supported.
    assert!(
        description.to_ascii_lowercase().contains("webhook"),
        "info.description should call out that webhooks are not implemented; got: {description}"
    );
    assert!(
        description.to_ascii_lowercase().contains("ask"),
        "info.description should call out that ask is not implemented; got: {description}"
    );

    // PUT/PATCH/DELETE on resource items ARE implemented now (see the resource
    // router + homes_registry coverage). The description must not still claim
    // otherwise, and the item path must document the verbs `properties` serves
    // (agent has update + delete permissions).
    assert!(
        !description.to_ascii_lowercase().contains("patch/delete"),
        "info.description still claims PATCH/DELETE are unimplemented; got: {description}"
    );
    let item = &body["paths"]["/v1/properties/{id}"];
    assert!(item["get"].is_object(), "GET on item path is documented");
    assert!(
        item["put"].is_object(),
        "PUT /v1/properties/{{id}} is implemented; spec must document it"
    );
    assert!(
        item["patch"].is_object(),
        "PATCH /v1/properties/{{id}} is implemented; spec must document it"
    );
    assert!(
        item["delete"].is_object(),
        "DELETE /v1/properties/{{id}} is implemented; spec must document it"
    );
}

// ---------------------------------------------------------------------------
// YAML mirror
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openapi_yaml_endpoint_returns_yaml_with_matching_paths() {
    let app = TestApp::spawn().await;
    app.import_registry(&homes_yaml_path()).await;

    let yaml_resp = reqwest::Client::new()
        .get(app.url("/openapi.yaml"))
        .send()
        .await
        .expect("openapi.yaml request");
    assert_eq!(yaml_resp.status(), 200);
    let ctype = yaml_resp.headers()["content-type"]
        .to_str()
        .expect("content-type")
        .to_owned();
    assert!(
        ctype.contains("yaml"),
        "expected a yaml content-type, got {ctype:?}"
    );
    let yaml_body = yaml_resp.text().await.expect("openapi.yaml body");
    let yaml_value: Value = serde_yaml_ng::from_str(&yaml_body).expect("parse yaml as Value");

    let json_body: Value = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .send()
        .await
        .expect("openapi.json request")
        .json()
        .await
        .expect("openapi.json body");

    // Side-by-side: both formats must describe the same paths.
    let mut yaml_paths: Vec<String> = yaml_value["paths"]
        .as_object()
        .expect("yaml paths object")
        .keys()
        .cloned()
        .collect();
    let mut json_paths: Vec<String> = json_body["paths"]
        .as_object()
        .expect("json paths object")
        .keys()
        .cloned()
        .collect();
    yaml_paths.sort();
    json_paths.sort();
    assert_eq!(
        yaml_paths, json_paths,
        "yaml and json specs must list the same paths"
    );
}

// ---------------------------------------------------------------------------
// Disable flag
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openapi_endpoint_returns_404_when_disabled() {
    let app = TestApp::spawn_opts(SpawnOptions {
        openapi_enabled: false,
        ..Default::default()
    })
    .await;

    let json_resp = reqwest::Client::new()
        .get(app.url("/openapi.json"))
        .send()
        .await
        .expect("openapi.json request");
    assert_eq!(json_resp.status(), 404);

    let yaml_resp = reqwest::Client::new()
        .get(app.url("/openapi.yaml"))
        .send()
        .await
        .expect("openapi.yaml request");
    assert_eq!(yaml_resp.status(), 404);
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn walk<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = root;
    for segment in path {
        cur = cur.get(*segment)?;
    }
    Some(cur)
}
