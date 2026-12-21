use reqwest::StatusCode;
use serde_json::json;

use super::helpers::{create_post, expect_status, imported, record_path, titles, user_id, user_token};

#[tokio::test]
async fn list_filters_sorts_and_selects_fields() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;
    let author_id = user_id(&world, &token).await;

    for (title, status, published) in [
        ("alpha", "draft", false),
        ("bravo", "published", true),
        ("charlie", "published", true),
    ] {
        create_post(
            &world,
            &token,
            json!({
                "title": title,
                "body": format!("{title} body"),
                "status": status,
                "published": published,
                "author_id": author_id,
            }),
        )
        .await;
    }

    // Act
    let filtered = world
        .http()
        .get("/v1/posts?published=true&_sort=title")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET filtered posts");
    let filtered_body = expect_status(filtered, StatusCode::OK).await;

    let searched = world
        .http()
        .get("/v1/posts?title__contains=ALP")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET searched posts");
    let searched_body = expect_status(searched, StatusCode::OK).await;

    let sorted = world
        .http()
        .get("/v1/posts?_sort=-title&_limit=2")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET sorted posts");
    let sorted_body = expect_status(sorted, StatusCode::OK).await;

    let projected = world
        .http()
        .get("/v1/posts?fields=title&_sort=title&_limit=1")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET projected posts");
    let projected_body = expect_status(projected, StatusCode::OK).await;

    // Assert
    assert_eq!(titles(&filtered_body), vec!["bravo", "charlie"]);
    assert_eq!(titles(&searched_body), vec!["alpha"]);
    assert_eq!(titles(&sorted_body), vec!["charlie", "bravo"]);
    assert_eq!(sorted_body["meta"]["limit"], 2);
    assert_eq!(sorted_body["meta"]["total"], 3);
    assert_eq!(projected_body["data"][0]["attributes"]["title"], "alpha");
    assert!(
        projected_body["data"][0]["attributes"].get("body").is_none(),
        "fields=title should omit body, got {projected_body}"
    );
    assert!(
        projected_body["data"][0]["id"].as_str().is_some(),
        "fields=title should keep id, got {projected_body}"
    );
    assert!(
        projected_body["data"][0]["attributes"]["created_at"].as_str().is_some(),
        "fields=title should keep created_at, got {projected_body}"
    );
    assert!(
        projected_body["data"][0]["attributes"]["updated_at"].as_str().is_some(),
        "fields=title should keep updated_at, got {projected_body}"
    );
}

#[tokio::test]
async fn list_accepts_system_columns_in_fields() {
    // Arrange
    let world = imported().await;
    let (_admin, token) = user_token(&world, &["admin"]).await;
    world.serve().await;
    let author_id = user_id(&world, &token).await;
    let id = create_post(
        &world,
        &token,
        json!({
            "title": "alpha",
            "body": "alpha body",
            "status": "draft",
            "published": false,
            "author_id": author_id,
        }),
    )
    .await;

    // Act
    let by_id = world
        .http()
        .get("/v1/posts?fields=id")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts?fields=id");
    let by_id_body = expect_status(by_id, StatusCode::OK).await;

    let by_created = world
        .http()
        .get("/v1/posts?fields=created_at")
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts?fields=created_at");
    let by_created_body = expect_status(by_created, StatusCode::OK).await;

    let show_path = format!("{}?fields=updated_at", record_path("posts", &id));
    let shown = world
        .http()
        .get(&show_path)
        .bearer_auth(&token)
        .send()
        .await
        .expect("GET /v1/posts/{id}?fields=updated_at");
    let shown_body = expect_status(shown, StatusCode::OK).await;

    // Assert
    assert_eq!(by_id_body["data"][0]["id"], id);
    assert!(
        by_id_body["data"][0]["attributes"].get("title").is_none(),
        "fields=id should omit custom attributes, got {by_id_body}"
    );
    assert!(
        by_id_body["data"][0]["attributes"]["created_at"].as_str().is_some(),
        "fields=id should keep created_at, got {by_id_body}"
    );
    assert_eq!(by_created_body["data"][0]["id"], id);
    assert!(
        by_created_body["data"][0]["attributes"].get("title").is_none(),
        "fields=created_at should omit custom attributes, got {by_created_body}"
    );
    assert!(
        by_created_body["data"][0]["attributes"]["created_at"]
            .as_str()
            .is_some(),
        "fields=created_at should keep created_at, got {by_created_body}"
    );
    assert_eq!(shown_body["data"]["id"], id);
    assert!(
        shown_body["data"]["attributes"].get("title").is_none(),
        "fields=updated_at should omit custom attributes, got {shown_body}"
    );
    assert!(
        shown_body["data"]["attributes"]["updated_at"].as_str().is_some(),
        "fields=updated_at should keep updated_at, got {shown_body}"
    );
}
