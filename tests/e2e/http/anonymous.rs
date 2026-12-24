use reqwest::StatusCode;
use serde_json::json;

use crate::support::World;

use super::helpers::{document, error_code, expect_status, imported, record_path, titles, user_token};

async fn create_page(world: &World, token: &str, title: &str, slug: &str, published: bool) {
    let response = world
        .http()
        .post("/v1/pages")
        .bearer_auth(token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "pages",
            json!({
                "title": title,
                "slug": slug,
                "body": format!("{title} body"),
                "published": published,
            }),
        ))
        .send()
        .await
        .expect("POST /v1/pages");
    expect_status(response, StatusCode::CREATED).await;
}

#[tokio::test]
async fn anonymous_callers_read_published_pages() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;
    create_page(&world, &token, "Welcome", "welcome", true).await;
    create_page(&world, &token, "Secret", "secret", false).await;

    // Act
    let listed = world
        .http()
        .get("/v1/pages")
        .send()
        .await
        .expect("anonymous GET /v1/pages");
    let listed_body = expect_status(listed, StatusCode::OK).await;

    // Assert
    assert_eq!(titles(&listed_body), vec!["Welcome"]);
    assert_eq!(listed_body["data"][0]["attributes"]["slug"], "welcome");
    assert!(
        listed_body["data"][0]["attributes"].get("published").is_none(),
        "anonymous read fields omit published, got {listed_body}"
    );
}

#[tokio::test]
async fn anonymous_callers_cannot_write_pages() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .post("/v1/pages")
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "pages",
            json!({ "title": "Nope", "slug": "nope", "body": "x" }),
        ))
        .send()
        .await
        .expect("anonymous POST /v1/pages");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
}

#[tokio::test]
async fn unpublished_pages_are_hidden_from_anonymous_readers() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;
    let created = world
        .http()
        .post("/v1/pages")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "pages",
            json!({
                "title": "Draft",
                "slug": "draft",
                "body": "hidden",
                "published": false,
            }),
        ))
        .send()
        .await
        .expect("POST /v1/pages");
    let created_body = expect_status(created, StatusCode::CREATED).await;
    let id = created_body["data"]["id"].as_str().expect("id");

    // Act
    let path = record_path("pages", id);
    let response = world
        .http()
        .get(&path)
        .send()
        .await
        .expect("anonymous GET unpublished page");

    // Assert
    expect_status(response, StatusCode::NOT_FOUND).await;
}
