use reqwest::StatusCode;
use serde_json::json;

use super::helpers::{
    disable_posts, document, error_code, error_detail, expect_status, http_fixture, imported, user_token,
};

#[tokio::test]
async fn missing_token_is_unauthenticated() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world.http().get("/v1/posts").send().await.expect("GET /v1/posts");
    let body = expect_status(response, StatusCode::UNAUTHORIZED).await;

    // Assert
    assert_eq!(error_code(&body), "unauthenticated");
}

#[tokio::test]
async fn garbage_token_is_unauthenticated() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .get("/v1/posts")
        .bearer_auth("not-a-real-token")
        .send()
        .await
        .expect("GET /v1/posts");
    let body = expect_status(response, StatusCode::UNAUTHORIZED).await;

    // Assert
    assert_eq!(error_code(&body), "unauthenticated");
}

#[tokio::test]
async fn revoked_token_is_unauthenticated() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    let listed = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts");
    expect_status(listed, StatusCode::OK).await;

    world
        .http()
        .delete("/api/auth/token")
        .bearer_auth(&token)
        .send()
        .await
        .expect("DELETE /api/auth/token");

    // Act
    let response = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts");
    let body = expect_status(response, StatusCode::UNAUTHORIZED).await;

    // Assert
    assert_eq!(error_code(&body), "unauthenticated");
}

#[tokio::test]
async fn unknown_resource_is_not_found() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .get("/v1/nothing")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/nothing");
    let body = expect_status(response, StatusCode::NOT_FOUND).await;

    // Assert
    assert_eq!(error_code(&body), "not_found");
}

#[tokio::test]
async fn malformed_record_id_is_not_found() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .get("/v1/posts/not-a-uuid")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts/not-a-uuid");
    let body = expect_status(response, StatusCode::NOT_FOUND).await;

    // Assert
    assert_eq!(error_code(&body), "not_found");
}

#[tokio::test]
async fn invalid_json_body_is_rejected() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .body("{not json")
        .send()
        .await
        .expect("POST invalid JSON");
    let body = expect_status(response, StatusCode::BAD_REQUEST).await;

    // Assert
    assert_eq!(error_code(&body), "invalid_json");
}

#[tokio::test]
async fn invalid_jsonapi_document_is_rejected() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&json!({ "title": "no data wrapper" }))
        .send()
        .await
        .expect("POST invalid JSON:API");
    let body = expect_status(response, StatusCode::BAD_REQUEST).await;

    // Assert
    assert_eq!(error_code(&body), "bad_request");
}

#[tokio::test]
async fn unique_slug_conflict_returns_409() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    let first = world
        .http()
        .post("/v1/pages")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "pages",
            json!({ "title": "One", "slug": "same", "body": "a" }),
        ))
        .send()
        .await
        .expect("POST first page");
    expect_status(first, StatusCode::CREATED).await;

    // Act
    let second = world
        .http()
        .post("/v1/pages")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "pages",
            json!({ "title": "Two", "slug": "same", "body": "b" }),
        ))
        .send()
        .await
        .expect("POST duplicate slug");
    let body = expect_status(second, StatusCode::CONFLICT).await;

    // Assert
    assert_eq!(error_code(&body), "conflict");
}

#[tokio::test]
async fn read_only_resource_refuses_writes() {
    // Arrange
    let world = imported().await;
    world.import(http_fixture("notes.toml")).await.assert_success();
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let listed = world
        .http()
        .get("/v1/notes")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/notes");
    expect_status(listed, StatusCode::OK).await;

    let created = world
        .http()
        .post("/v1/notes")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document("notes", json!({ "title": "Nope" })))
        .send()
        .await
        .expect("POST /v1/notes");
    let body = expect_status(created, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
    assert!(
        error_detail(&body).contains("read-only"),
        "expected read-only refusal, got {body}"
    );
}

#[tokio::test]
async fn disabled_resource_is_not_found() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    disable_posts(&world).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET disabled /v1/posts");
    let body = expect_status(response, StatusCode::NOT_FOUND).await;

    // Assert
    assert_eq!(error_code(&body), "not_found");
}
