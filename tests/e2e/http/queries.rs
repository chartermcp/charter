use reqwest::StatusCode;
use serde_json::json;

use super::helpers::{create_post, expect_status, imported, titles, user_id, user_token};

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
}
