use reqwest::StatusCode;
use serde_json::json;

use super::helpers::{document, document_with_id, expect_status, imported, record_path, titles, user_id, user_token};

#[tokio::test]
async fn posts_go_through_create_show_list_patch_put_and_delete() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;
    let author_id = user_id(&world, &token).await;

    // Act
    let created = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "posts",
            json!({
                "title": "Hello",
                "body": "First post",
                "author_id": author_id,
            }),
        ))
        .send()
        .await
        .expect("POST /v1/posts");
    let created_body = expect_status(created, StatusCode::CREATED).await;
    let id = created_body["data"]["id"].as_str().expect("id").to_string();

    let path = record_path("posts", &id);
    let shown = world
        .http()
        .get(&path)
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts/{id}");
    let shown_body = expect_status(shown, StatusCode::OK).await;

    let listed = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts");
    let listed_body = expect_status(listed, StatusCode::OK).await;

    let patched = world
        .http()
        .patch(&path)
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document_with_id("posts", &id, json!({ "title": "Patched" })))
        .send()
        .await
        .expect("PATCH /v1/posts/{id}");
    let patched_body = expect_status(patched, StatusCode::OK).await;

    let replaced = world
        .http()
        .put(&path)
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document_with_id(
            "posts",
            &id,
            json!({
                "title": "Replaced",
                "body": "Rewritten",
                "status": "published",
                "published": true,
                "author_id": author_id,
            }),
        ))
        .send()
        .await
        .expect("PUT /v1/posts/{id}");
    let replaced_body = expect_status(replaced, StatusCode::OK).await;

    let deleted = world
        .http()
        .delete(&path)
        .bearer_auth(&token)
        .send()
        .await
        .expect("DELETE /v1/posts/{id}");

    let missing = world
        .http()
        .get(&path)
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET deleted post");

    // Assert
    assert_eq!(created_body["data"]["type"], "posts");
    assert_eq!(created_body["data"]["attributes"]["title"], "Hello");
    assert_eq!(created_body["data"]["attributes"]["status"], "draft");
    assert_eq!(shown_body["data"]["id"], id);
    assert_eq!(shown_body["data"]["attributes"]["body"], "First post");
    assert_eq!(titles(&listed_body), vec!["Hello"]);
    assert_eq!(listed_body["meta"]["total"], 1);
    assert_eq!(patched_body["data"]["attributes"]["title"], "Patched");
    assert_eq!(patched_body["data"]["attributes"]["body"], "First post");
    assert_eq!(replaced_body["data"]["attributes"]["title"], "Replaced");
    assert_eq!(replaced_body["data"]["attributes"]["published"], true);
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    expect_status(missing, StatusCode::NOT_FOUND).await;
}
