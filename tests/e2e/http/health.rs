use reqwest::StatusCode;

use super::helpers::{expect_status, imported};

#[tokio::test]
async fn get_up_returns_success() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world.http().get("/up").send().await.expect("GET /up");

    // Assert
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn openapi_json_lists_imported_resources() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .get("/openapi.json")
        .send()
        .await
        .expect("GET /openapi.json");
    let body = expect_status(response, StatusCode::OK).await;

    // Assert
    assert!(
        body["paths"]["/v1/posts"].is_object(),
        "openapi should describe /v1/posts, got {body}"
    );
    assert!(
        body["paths"]["/v1/pages"].is_object(),
        "openapi should describe /v1/pages, got {body}"
    );
}

#[tokio::test]
async fn llms_txt_renders() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world.http().get("/llms.txt").send().await.expect("GET /llms.txt");
    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let body = response.text().await.expect("llms.txt body");

    // Assert
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        content_type.contains("text/markdown"),
        "GET /llms.txt should return Markdown, got {content_type}: {body}"
    );
    assert!(
        body.starts_with("# ") && body.contains("docs/posts.md"),
        "GET /llms.txt should describe the imported API, got {body}"
    );
}

#[tokio::test]
async fn docs_index_renders() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    let response = world.http().get("/docs").send().await.expect("GET /docs");
    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let body = response.text().await.expect("docs body");

    // Assert
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        content_type.contains("text/html"),
        "GET /docs should return HTML, got {content_type}: {body}"
    );
    assert!(
        body.contains("<!DOCTYPE html>") && body.contains(r"docs\/Index"),
        "GET /docs should render the docs index, got {body}"
    );
}
