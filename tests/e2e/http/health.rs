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
async fn docs_index_renders() {
    // Arrange
    let world = imported().await;
    world.serve().await;

    // Act
    // The e2e serve cwd has no `resources/views`, so ask for the Inertia JSON document.
    let response = world
        .http()
        .get("/docs")
        .header("X-Inertia", "true")
        .send()
        .await
        .expect("GET /docs");
    let status = response.status();
    let body = response.text().await.expect("docs body");

    // Assert
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("docs/Index"),
        "GET /docs should render the docs index, got {body}"
    );
}
