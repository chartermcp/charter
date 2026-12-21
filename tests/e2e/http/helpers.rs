//! Shared arrange/act helpers for HTTP e2e tests.

use std::path::PathBuf;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::support::{Cli, FIXTURE, Person, World, person};

/// Password used for every e2e user. Meets the 8-character minimum.
pub const PASSWORD: &str = "password1";

/// Fresh database with the default fixture imported. Call [`World::serve`] after any extra CLI arrange.
pub async fn imported() -> World {
    let world = World::fresh().await;
    world.import(FIXTURE).await.assert_success();
    world
}

/// Create a user with `roles`, issue a token, and return both.
pub async fn user_token(world: &World, roles: &[&str]) -> (Person, String) {
    let person = person();
    world.create_user(&person.name, &person.email, PASSWORD, roles).await;
    let token = world.issue_token(&person.email).await;
    (person, token)
}

/// Path of one `/v1/{resource}/{id}` record.
#[must_use]
pub fn record_path(resource: &str, id: &str) -> String {
    format!("/v1/{resource}/{id}")
}

/// JSON:API create/update document for `resource`.
#[must_use]
pub fn document(resource: &str, attributes: Value) -> Value {
    json!({ "data": { "type": resource, "attributes": attributes } })
}

/// JSON:API document that also carries the record id, for `PUT`/`PATCH`.
#[must_use]
pub fn document_with_id(resource: &str, id: &str, attributes: Value) -> Value {
    json!({ "data": { "type": resource, "id": id, "attributes": attributes } })
}

/// Read a response body as JSON, including the status in assertion messages.
pub async fn json_body(response: reqwest::Response) -> (StatusCode, Value) {
    let status = response.status();
    let text = response.text().await.expect("response body");
    let body = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    (status, body)
}

/// Assert `status` and return the JSON body.
pub async fn expect_status(response: reqwest::Response, expected: StatusCode) -> Value {
    let (status, body) = json_body(response).await;
    assert_eq!(status, expected, "unexpected status, body: {body}");
    body
}

/// First JSON:API error `code`.
#[must_use]
pub fn error_code(body: &Value) -> &str {
    body["errors"][0]["code"].as_str().unwrap_or("")
}

/// First JSON:API error `detail`.
#[must_use]
pub fn error_detail(body: &Value) -> &str {
    body["errors"][0]["detail"].as_str().unwrap_or("")
}

/// `GET /api/user` id for this token.
pub async fn user_id(world: &World, token: &str) -> String {
    let response = world
        .http()
        .get("/api/user")
        .bearer_auth(token)
        .send()
        .await
        .expect("GET /api/user");
    let body = expect_status(response, StatusCode::OK).await;
    body["id"].as_str().expect("user id").to_string()
}

/// Create a post as `token` and return its id.
pub async fn create_post(world: &World, token: &str, attributes: Value) -> String {
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(token)
        .json(&document("posts", attributes))
        .send()
        .await
        .expect("POST /v1/posts");
    let body = expect_status(response, StatusCode::CREATED).await;
    body["data"]["id"].as_str().expect("post id").to_string()
}

/// Titles from a JSON:API collection, in response order.
#[must_use]
pub fn titles(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .expect("data")
        .iter()
        .map(|row| row["attributes"]["title"].as_str().expect("title").to_string())
        .collect()
}

/// UUID on the CLI table row that contains `needle`.
#[must_use]
pub fn id_from_list(output: &str, needle: &str) -> String {
    for line in output.lines() {
        if !line.contains(needle) {
            continue;
        }
        if let Some(id) = uuid_in(line) {
            return id;
        }
    }
    panic!("no id for `{needle}` in:\n{output}");
}

fn uuid_in(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|token| {
        let token = token.trim_matches(|c: char| !c.is_ascii_hexdigit() && c != '-');
        if token.len() == 36 && token.chars().filter(|c| *c == '-').count() == 4 {
            Some(token.to_string())
        } else {
            None
        }
    })
}

/// Absolute path of a TOML fixture that lives next to these HTTP tests.
#[must_use]
pub fn http_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/e2e/http")
        .join(name)
}

/// Run a CLI command with `-n` so confirms take their defaults.
pub async fn cli_n(world: &World, args: impl IntoIterator<Item = impl AsRef<str>>) {
    world.cli_with(Cli::new(args).no_interaction()).await.assert_success();
}

/// Grant the `public` role published-page read, matching anonymous HTTP callers.
pub async fn grant_public_page_read(world: &World) {
    cli_n(world, ["roles:create", "public", "Anonymous page readers"]).await;

    let roles = world.cli(["roles:list"]).await;
    roles.assert_success();
    let role_id = id_from_list(&roles.stdout, "public");

    let resources = world.cli(["resources:list"]).await;
    resources.assert_success();
    let pages_id = id_from_list(&resources.stdout, "pages");

    cli_n(
        world,
        [
            "permissions:create",
            &role_id,
            &pages_id,
            "read",
            "id,title,slug,body",
            r#"[{"field":"published","operator":"eq","value":true}]"#,
            "[]",
            "Anonymous published pages",
        ],
    )
    .await;
}

/// Disable `posts` through the CLI. Confirm defaults to no, so this answers the prompt.
pub async fn disable_posts(world: &World) {
    let resources = world.cli(["resources:list"]).await;
    resources.assert_success();
    let id = id_from_list(&resources.stdout, "posts");
    world
        .cli_with(Cli::new(["resources:disable", &id]).stdin("y\n"))
        .await
        .assert_success();
}
