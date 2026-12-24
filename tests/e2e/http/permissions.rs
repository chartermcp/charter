use reqwest::StatusCode;
use serde_json::json;

use super::helpers::{
    cli_n, create_post, document, document_with_id, error_code, error_detail, expect_status, id_from_list, imported,
    record_path, titles, user_id, user_token,
};

#[tokio::test]
async fn viewer_cannot_create_posts() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_viewer, viewer_token) = user_token(&world, &["viewer"]).await;
    world.serve().await;
    let author_id = user_id(&world, &admin_token).await;

    // Act
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&viewer_token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "posts",
            json!({
                "title": "Should not land",
                "body": "nope",
                "author_id": author_id,
            }),
        ))
        .send()
        .await
        .expect("POST /v1/posts as viewer");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    let listed = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&admin_token)
        .send()
        .await
        .expect("GET /v1/posts as admin");
    let listed_body = expect_status(listed, StatusCode::OK).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
    assert_eq!(
        error_detail(&body),
        "creating posts records is not allowed for your role"
    );
    assert_eq!(listed_body["meta"]["total"], 0);
}

#[tokio::test]
async fn viewer_cannot_update_posts() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_viewer, viewer_token) = user_token(&world, &["viewer"]).await;
    world.serve().await;
    let author_id = user_id(&world, &admin_token).await;
    let id = create_post(
        &world,
        &admin_token,
        json!({
            "title": "Visible",
            "body": "keep",
            "published": true,
            "status": "published",
            "author_id": author_id,
        }),
    )
    .await;

    // Act
    let response = world
        .http()
        .patch(&record_path("posts", &id))
        .bearer_auth(&viewer_token)
        .header("content-type", "application/vnd.api+json")
        .json(&document_with_id("posts", &id, json!({ "title": "Hacked" })))
        .send()
        .await
        .expect("PATCH /v1/posts as viewer");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    let shown = world
        .http()
        .get(&record_path("posts", &id))
        .bearer_auth(&admin_token)
        .send()
        .await
        .expect("GET /v1/posts/{id}");
    let shown_body = expect_status(shown, StatusCode::OK).await;

    // Assert
    assert_eq!(
        error_detail(&body),
        "updating posts records is not allowed for your role"
    );
    assert_eq!(shown_body["data"]["attributes"]["title"], "Visible");
}

#[tokio::test]
async fn editor_cannot_delete_posts() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_editor, editor_token) = user_token(&world, &["editor"]).await;
    world.serve().await;
    let author_id = user_id(&world, &admin_token).await;
    let id = create_post(
        &world,
        &admin_token,
        json!({
            "title": "Keep me",
            "body": "still here",
            "author_id": author_id,
        }),
    )
    .await;

    // Act
    let response = world
        .http()
        .delete(&record_path("posts", &id))
        .bearer_auth(&editor_token)
        .send()
        .await
        .expect("DELETE /v1/posts as editor");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    let shown = world
        .http()
        .get(&record_path("posts", &id))
        .bearer_auth(&admin_token)
        .send()
        .await
        .expect("GET /v1/posts/{id}");

    // Assert
    assert_eq!(
        error_detail(&body),
        "deleting posts records is not allowed for your role"
    );
    expect_status(shown, StatusCode::OK).await;
}

#[tokio::test]
async fn viewer_cannot_request_unreadable_fields() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_viewer, viewer_token) = user_token(&world, &["viewer"]).await;
    world.serve().await;
    let author_id = user_id(&world, &admin_token).await;
    create_post(
        &world,
        &admin_token,
        json!({
            "title": "Visible",
            "body": "secret body",
            "published": true,
            "status": "published",
            "author_id": author_id,
        }),
    )
    .await;

    // Act
    let response = world
        .http()
        .get("/v1/posts?fields=body")
        .bearer_auth(&viewer_token)
        .send()
        .await
        .expect("GET /v1/posts?fields=body as viewer");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
}

#[tokio::test]
async fn editor_cannot_write_unwritable_update_fields() {
    // Arrange
    let world = imported().await;
    let (_editor, token) = user_token(&world, &["editor"]).await;
    world.serve().await;
    let author_id = user_id(&world, &token).await;
    let id = create_post(
        &world,
        &token,
        json!({
            "title": "Editable",
            "body": "text",
            "author_id": author_id,
        }),
    )
    .await;

    // Act
    let response = world
        .http()
        .patch(&record_path("posts", &id))
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document_with_id("posts", &id, json!({ "author_id": author_id })))
        .send()
        .await
        .expect("PATCH author_id as editor");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
    assert!(
        error_detail(&body).contains("author_id"),
        "expected author_id write refusal, got {body}"
    );
}

#[tokio::test]
async fn write_response_omits_fields_the_role_cannot_read() {
    // Arrange
    let world = imported().await;
    cli_n(&world, ["roles:create", "scribe", "Write body, read title only"]).await;

    let roles = world.cli(["roles:list"]).await;
    roles.assert_success();
    let role_id = id_from_list(&roles.stdout, "scribe");

    let resources = world.cli(["resources:list"]).await;
    resources.assert_success();
    let posts_id = id_from_list(&resources.stdout, "posts");

    cli_n(
        &world,
        [
            "permissions:create",
            &role_id,
            &posts_id,
            "create",
            "title,body,author_id",
            "[]",
            "[]",
            "Scribe create",
        ],
    )
    .await;
    cli_n(
        &world,
        [
            "permissions:create",
            &role_id,
            &posts_id,
            "read",
            "id,title,author_id",
            "[]",
            "[]",
            "Scribe read",
        ],
    )
    .await;

    let (_scribe, token) = user_token(&world, &["scribe"]).await;
    world.serve().await;
    let author_id = user_id(&world, &token).await;

    // Act
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "posts",
            json!({
                "title": "Mine",
                "body": "secret body",
                "author_id": author_id,
            }),
        ))
        .send()
        .await
        .expect("POST /v1/posts as scribe");
    let body = expect_status(response, StatusCode::CREATED).await;

    // Assert
    assert_eq!(body["data"]["attributes"]["title"], "Mine");
    assert!(
        body["data"]["attributes"].get("body").is_none(),
        "write response must omit body, got {body}"
    );
}

#[tokio::test]
async fn author_cannot_read_another_authors_post() {
    // Arrange
    let world = imported().await;
    let (_author_a, token_a) = user_token(&world, &["author"]).await;
    let (_author_b, token_b) = user_token(&world, &["author"]).await;
    world.serve().await;
    let id = create_post(&world, &token_b, json!({ "title": "B only", "body": "private" })).await;

    // Act
    let response = world
        .http()
        .get(&record_path("posts", &id))
        .bearer_auth(&token_a)
        .send()
        .await
        .expect("GET other author's post");

    // Assert
    expect_status(response, StatusCode::NOT_FOUND).await;
}

#[tokio::test]
async fn author_cannot_patch_another_authors_post() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_author_a, token_a) = user_token(&world, &["author"]).await;
    let (_author_b, token_b) = user_token(&world, &["author"]).await;
    world.serve().await;
    let id = create_post(&world, &token_b, json!({ "title": "B only", "body": "private" })).await;

    // Act
    let response = world
        .http()
        .patch(&record_path("posts", &id))
        .bearer_auth(&token_a)
        .header("content-type", "application/vnd.api+json")
        .json(&document_with_id("posts", &id, json!({ "title": "Stolen" })))
        .send()
        .await
        .expect("PATCH other author's post");

    let shown = world
        .http()
        .get(&record_path("posts", &id))
        .bearer_auth(&admin_token)
        .send()
        .await
        .expect("GET /v1/posts/{id} as admin");
    let shown_body = expect_status(shown, StatusCode::OK).await;

    // Assert
    expect_status(response, StatusCode::NOT_FOUND).await;
    assert_eq!(shown_body["data"]["attributes"]["title"], "B only");
}

#[tokio::test]
async fn author_cannot_delete_another_authors_post() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_author_a, token_a) = user_token(&world, &["author"]).await;
    let (_author_b, token_b) = user_token(&world, &["author"]).await;
    world.serve().await;
    let id = create_post(&world, &token_b, json!({ "title": "B only", "body": "private" })).await;

    // Act
    let response = world
        .http()
        .delete(&record_path("posts", &id))
        .bearer_auth(&token_a)
        .send()
        .await
        .expect("DELETE other author's post");

    let shown = world
        .http()
        .get(&record_path("posts", &id))
        .bearer_auth(&admin_token)
        .send()
        .await
        .expect("GET /v1/posts/{id} as admin");

    // Assert
    expect_status(response, StatusCode::NOT_FOUND).await;
    expect_status(shown, StatusCode::OK).await;
}

#[tokio::test]
async fn author_create_that_violates_a_check_is_forbidden() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_author, token) = user_token(&world, &["author"]).await;
    world.serve().await;

    // Act
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document(
            "posts",
            json!({
                "title": "Live",
                "body": "nope",
                "status": "published",
            }),
        ))
        .send()
        .await
        .expect("POST published status as author");
    let body = expect_status(response, StatusCode::FORBIDDEN).await;

    let listed = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&admin_token)
        .send()
        .await
        .expect("GET /v1/posts as admin");
    let listed_body = expect_status(listed, StatusCode::OK).await;

    // Assert
    assert_eq!(error_code(&body), "forbidden");
    assert_eq!(listed_body["meta"]["total"], 0);
}

#[tokio::test]
async fn author_create_fills_defaulted_check_fields() {
    // Arrange
    let world = imported().await;
    let (_author, token) = user_token(&world, &["author"]).await;
    world.serve().await;
    let author_id = user_id(&world, &token).await;

    // Act
    let response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document("posts", json!({ "title": "Draft", "body": "filled" })))
        .send()
        .await
        .expect("POST /v1/posts as author");
    let body = expect_status(response, StatusCode::CREATED).await;

    // Assert
    assert_eq!(body["data"]["attributes"]["author_id"], author_id);
    assert_eq!(body["data"]["attributes"]["published"], false);
    assert_eq!(body["data"]["attributes"]["status"], "draft");
}

#[tokio::test]
async fn user_without_a_role_cannot_list_or_create() {
    // Arrange
    let world = imported().await;
    let (_nobody, token) = user_token(&world, &[]).await;
    world.serve().await;

    // Act
    let listed = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts with no role");
    let listed_body = expect_status(listed, StatusCode::FORBIDDEN).await;

    let created = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&token)
        .header("content-type", "application/vnd.api+json")
        .json(&document("posts", json!({ "title": "Nope", "body": "nope" })))
        .send()
        .await
        .expect("POST /v1/posts with no role");
    let created_body = expect_status(created, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_detail(&listed_body), "listing posts is not allowed for your role");
    assert_eq!(
        error_detail(&created_body),
        "creating posts records is not allowed for your role"
    );
}

#[tokio::test]
async fn editor_accepts_a_body_the_author_role_rejects() {
    // Arrange
    let world = imported().await;
    let (_editor, editor_token) = user_token(&world, &["editor"]).await;
    let (_author, author_token) = user_token(&world, &["author"]).await;
    world.serve().await;
    let editor_id = user_id(&world, &editor_token).await;
    let body = document(
        "posts",
        json!({
            "title": "Cross role",
            "body": "same payload",
            "status": "published",
            "published": true,
            "author_id": editor_id,
        }),
    );

    // Act
    let editor_response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&editor_token)
        .header("content-type", "application/vnd.api+json")
        .json(&body)
        .send()
        .await
        .expect("POST as editor");
    expect_status(editor_response, StatusCode::CREATED).await;

    let author_response = world
        .http()
        .post("/v1/posts")
        .bearer_auth(&author_token)
        .header("content-type", "application/vnd.api+json")
        .json(&body)
        .send()
        .await
        .expect("POST as author");
    let author_body = expect_status(author_response, StatusCode::FORBIDDEN).await;

    // Assert
    assert_eq!(error_code(&author_body), "forbidden");
}

#[tokio::test]
async fn viewer_list_hides_unpublished_posts() {
    // Arrange
    let world = imported().await;
    let (_admin, admin_token) = user_token(&world, &["admin"]).await;
    let (_viewer, viewer_token) = user_token(&world, &["viewer"]).await;
    world.serve().await;
    let author_id = user_id(&world, &admin_token).await;
    create_post(
        &world,
        &admin_token,
        json!({
            "title": "Public",
            "body": "shown",
            "published": true,
            "status": "published",
            "author_id": author_id,
        }),
    )
    .await;
    create_post(
        &world,
        &admin_token,
        json!({
            "title": "Hidden",
            "body": "draft",
            "published": false,
            "author_id": author_id,
        }),
    )
    .await;

    // Act
    let response = world
        .http()
        .get("/v1/posts")
        .bearer_auth(&viewer_token)
        .send()
        .await
        .expect("GET /v1/posts as viewer");
    let body = expect_status(response, StatusCode::OK).await;

    // Assert
    assert_eq!(titles(&body), vec!["Public"]);
    assert!(
        body["data"][0]["attributes"].get("body").is_none(),
        "viewer read fields omit body, got {body}"
    );
}
