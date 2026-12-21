use reqwest::StatusCode;
use serde_json::json;

use crate::support::person;

use super::helpers::{PASSWORD, error_code, expect_status, imported, user_token};

#[tokio::test]
async fn password_issues_a_token_that_reads_the_current_user() {
    // Arrange
    let world = imported().await;
    let (admin, _) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let issued = world
        .http()
        .post("/api/auth/token")
        .json(&json!({ "email": admin.email, "password": PASSWORD, "name": "e2e" }))
        .send()
        .await
        .expect("POST /api/auth/token");
    let token_body = expect_status(issued, StatusCode::CREATED).await;
    let token = token_body["access_token"].as_str().expect("access_token");

    let profile = world
        .http()
        .get("/api/user")
        .bearer_auth(token)
        .send()
        .await
        .expect("GET /api/user");
    let user = expect_status(profile, StatusCode::OK).await;

    // Assert
    assert_eq!(token_body["token_type"], "Bearer");
    assert_eq!(user["email"], admin.email);
    assert_eq!(user["name"], admin.name);
    assert!(
        user["roles"]
            .as_array()
            .is_some_and(|roles| roles.iter().any(|role| role["name"] == "admin")),
        "profile should include the admin role, got {user}"
    );
}

#[tokio::test]
async fn wrong_password_cannot_issue_a_token() {
    // Arrange
    let world = imported().await;
    let (admin, _) = user_token(&world, &["admin"]).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .post("/api/auth/token")
        .json(&json!({ "email": admin.email, "password": "wrong-password" }))
        .send()
        .await
        .expect("POST /api/auth/token");
    let body = expect_status(response, StatusCode::UNAUTHORIZED).await;

    // Assert
    assert_eq!(error_code(&body), "unauthenticated");
}

#[tokio::test]
async fn signup_is_refused_when_disabled() {
    // Arrange
    let world = imported().await;
    world.serve().await;
    let newbie = person();

    // Act
    let response = world
        .http()
        .post("/api/users")
        .json(&json!({
            "name": newbie.name,
            "email": newbie.email,
            "password": PASSWORD,
        }))
        .send()
        .await
        .expect("POST /api/users");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
    assert!(
        body.to_string().contains("signups are disabled"),
        "expected signup refusal, got {body}"
    );
}

#[tokio::test]
async fn revoked_http_token_cannot_read_the_current_user() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;

    world
        .http()
        .get("/api/user")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /api/user")
        .error_for_status()
        .expect("token works before revoke");

    // Act
    let revoked = world
        .http()
        .delete("/api/auth/token")
        .bearer_auth(&token)
        .send()
        .await
        .expect("DELETE /api/auth/token");
    assert_eq!(revoked.status(), StatusCode::NO_CONTENT);

    let response = world
        .http()
        .get("/api/user")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /api/user after revoke");
    let body = expect_status(response, StatusCode::UNAUTHORIZED).await;

    // Assert
    assert_eq!(error_code(&body), "unauthenticated");
}
