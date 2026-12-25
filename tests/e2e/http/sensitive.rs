use reqwest::StatusCode;
use serde_json::json;

use super::helpers::{document, error_code, expect_status, record_path, user_token};
use crate::support::World;

const MASK: &str = "••••••••";

#[tokio::test]
async fn rest_reads_mask_sensitive_fields_and_ignore_reveal_when_the_env_is_unset() {
    // Arrange
    let world = World::fresh().await;
    world.import("sensitive.toml").await.assert_success();
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let created = world
        .http()
        .post("/v1/vaults")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "vaults",
            json!({
                "title": "Prod",
                "api_key": "sk_live_secret",
            }),
        ))
        .send()
        .await
        .expect("POST /v1/vaults");
    let created_body = expect_status(created, StatusCode::CREATED).await;
    let id = created_body["data"]["id"].as_str().expect("id").to_string();
    let path = record_path("vaults", &id);
    let reveal_path = format!("{path}?reveal=true");

    let shown = world
        .http()
        .get(&path)
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/vaults/{id}");
    let shown_body = expect_status(shown, StatusCode::OK).await;

    let revealed = world
        .http()
        .get(&reveal_path)
        .bearer_auth(&token)
        .header("X-Reveal-Secrets", "true")
        .send()
        .await
        .expect("GET reveal");
    let revealed_body = expect_status(revealed, StatusCode::OK).await;

    let filtered = world
        .http()
        .get("/v1/vaults?api_key=sk_live_secret")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET filtered vaults");
    let filtered_body = expect_status(filtered, StatusCode::BAD_REQUEST).await;

    // Assert
    assert_eq!(created_body["data"]["attributes"]["title"], "Prod");
    assert_eq!(created_body["data"]["attributes"]["api_key"], MASK);
    assert_eq!(shown_body["data"]["attributes"]["api_key"], MASK);
    assert_eq!(shown_body["data"]["attributes"]["title"], "Prod");
    assert_eq!(revealed_body["data"]["attributes"]["api_key"], MASK);
    assert_eq!(error_code(&filtered_body), "invalid_query_param");
}
