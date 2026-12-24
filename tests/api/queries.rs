use app::support::authz::Action;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

use crate::support::{ALL, posts};

const JSON_API: &str = "application/vnd.api+json";

async fn seeded(app: &Application) -> laravel::Result<String> {
    let api = posts(app, &[(Action::Read, ALL), (Action::Create, ALL)]).await?;

    for (title, body, views) in [
        ("alpha", "first post", 10),
        ("bravo", "second post", 20),
        ("charlie", "third", 30),
        ("delta", "fourth", 40),
    ] {
        app.post("/v1/posts")
            .token(&api.token)
            .json(json!({ "data": { "type": "posts", "attributes": { "title": title, "body": body, "views": views, "published": views > 20 } } }))
            .header("content-type", JSON_API)
            .await
            .assert_created();
    }

    Ok(api.token)
}

fn titles(response: &TestResponse) -> Vec<String> {
    response.json()["data"]
        .as_array()
        .expect("data")
        .iter()
        .map(|row| row["attributes"]["title"].as_str().expect("title").to_string())
        .collect()
}

#[laravel::test]
async fn comparison_and_set_operators_filter_rows(app: Application) -> laravel::Result<()> {
    let token = seeded(&app).await?;

    for (query, expected) in [
        ("views__gt=20", vec!["charlie", "delta"]),
        ("views__gte=20&_sort=views", vec!["bravo", "charlie", "delta"]),
        ("views__lt=20", vec!["alpha"]),
        ("views__lte=20&_sort=views", vec!["alpha", "bravo"]),
        ("title=bravo", vec!["bravo"]),
        ("title__neq=bravo&_sort=title", vec!["alpha", "charlie", "delta"]),
        ("title__in=alpha,delta&_sort=title", vec!["alpha", "delta"]),
        ("title__nin=alpha,delta&_sort=title", vec!["bravo", "charlie"]),
        ("published=true&_sort=title", vec!["charlie", "delta"]),
        ("body__is_null=true", vec![]),
        ("body__is_not_null=true&_limit=1&_sort=title", vec!["alpha"]),
    ] {
        let response = app.get(format!("/v1/posts?{query}")).token(&token).await;

        response.assert_ok();
        assert_eq!(titles(&response), expected, "query {query}");
    }

    Ok(())
}

#[laravel::test]
async fn text_operators_need_searchable_fields(app: Application) -> laravel::Result<()> {
    let token = seeded(&app).await?;

    for (query, expected) in [
        ("title__contains=LPH&_sort=title", vec!["alpha"]),
        ("title__starts_with=b", vec!["bravo"]),
        ("title__ends_with=ta", vec!["delta"]),
        ("title__ilike=%25AR%25", vec!["charlie"]),
        ("title__like=%25AR%25", vec![]),
    ] {
        let response = app.get(format!("/v1/posts?{query}")).token(&token).await;

        response.assert_ok();
        assert_eq!(titles(&response), expected, "query {query}");
    }

    app.get("/v1/posts?views__contains=1")
        .token(&token)
        .await
        .assert_bad_request()
        .assert_json(json!({ "errors": [{ "code": "field_not_searchable" }] }));

    Ok(())
}

#[laravel::test]
async fn sorting_paging_and_projection(app: Application) -> laravel::Result<()> {
    let token = seeded(&app).await?;

    let page = app.get("/v1/posts?_sort=-views&_limit=2&_offset=2").token(&token).await;

    page.assert_ok().assert_json(json!({ "meta": {
        "limit": 2, "offset": 2, "total": 4, "pages": 2, "currentPage": 2,
    } }));
    assert_eq!(titles(&page), vec!["bravo", "alpha"]);

    let projected = app
        .get("/v1/posts?fields=title&_sort=title&_limit=1")
        .token(&token)
        .await;

    projected
        .assert_ok()
        .assert_json_path("data.0.attributes.title", "alpha")
        .assert_json_missing_path("data.0.attributes.views");
    assert!(projected.json()["data"][0]["id"].as_str().is_some());
    assert!(
        projected.json()["data"][0]["attributes"]["created_at"]
            .as_str()
            .is_some()
    );
    assert!(
        projected.json()["data"][0]["attributes"]["updated_at"]
            .as_str()
            .is_some()
    );

    app.get("/v1/posts?_sort=body")
        .token(&token)
        .await
        .assert_bad_request()
        .assert_json(json!({ "errors": [{ "code": "field_not_sortable" }] }));
    app.get("/v1/posts?_limit=5000")
        .token(&token)
        .await
        .assert_bad_request();
    app.get("/v1/posts?_offset=100001")
        .token(&token)
        .await
        .assert_bad_request();
    app.get("/v1/posts?include=author")
        .token(&token)
        .await
        .assert_bad_request();
    app.get("/v1/posts?title__regex=x")
        .token(&token)
        .await
        .assert_bad_request();

    Ok(())
}

#[laravel::test]
async fn system_columns_stay_visible_and_fields_accepts_them(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Read, &["title"]), (Action::Create, ALL)]).await?;

    app.post("/v1/posts")
        .token(&api.token)
        .json(json!({ "data": { "type": "posts", "attributes": { "title": "alpha", "body": "secret" } } }))
        .header("content-type", JSON_API)
        .await
        .assert_created();

    let listed = app.get("/v1/posts").token(&api.token).await;
    listed
        .assert_ok()
        .assert_json_path("data.0.attributes.title", "alpha")
        .assert_json_missing_path("data.0.attributes.body");
    let id = listed.json()["data"][0]["id"].as_str().expect("id").to_string();
    assert!(listed.json()["data"][0]["attributes"]["created_at"].as_str().is_some());
    assert!(listed.json()["data"][0]["attributes"]["updated_at"].as_str().is_some());

    for query in [
        "fields=id",
        "fields=created_at",
        "fields=updated_at",
        "fields=id,created_at",
    ] {
        let response = app.get(format!("/v1/posts?{query}")).token(&api.token).await;

        response
            .assert_ok()
            .assert_json_path("data.0.id", id.as_str())
            .assert_json_missing_path("data.0.attributes.title")
            .assert_json_missing_path("data.0.attributes.id");
        assert!(
            response.json()["data"][0]["attributes"]["created_at"]
                .as_str()
                .is_some(),
            "{query} should keep created_at"
        );
        assert!(
            response.json()["data"][0]["attributes"]["updated_at"]
                .as_str()
                .is_some(),
            "{query} should keep updated_at"
        );
    }

    app.get("/v1/posts?fields=id,title")
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.0.id", id.as_str())
        .assert_json_path("data.0.attributes.title", "alpha");

    app.get(format!("/v1/posts/{id}?fields=created_at"))
        .token(&api.token)
        .await
        .assert_ok()
        .assert_json_path("data.id", id.as_str())
        .assert_json_missing_path("data.attributes.title");

    app.get("/v1/posts?fields=body")
        .token(&api.token)
        .await
        .assert_forbidden();
    app.get("/v1/posts?fields=nope")
        .token(&api.token)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn permission_filters_always_apply_on_top_of_client_filters(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Create, ALL)]).await?;

    api.role
        .give_permission_to(
            &api.resource,
            Action::Read,
            crate::support::names(ALL),
            Some(json!([{ "field": "published", "operator": "eq", "value": true }])),
            None,
            None,
        )
        .await?;

    for (title, published) in [("visible", true), ("hidden", false)] {
        app.post("/v1/posts")
            .token(&api.token)
            .json(json!({ "data": { "type": "posts", "attributes": { "title": title, "published": published } } }))
            .header("content-type", JSON_API)
            .await
            .assert_created();
    }

    let all = app.get("/v1/posts").token(&api.token).await;
    assert_eq!(titles(&all), vec!["visible"]);

    let asking_for_hidden = app.get("/v1/posts?published=false").token(&api.token).await;
    assert_eq!(titles(&asking_for_hidden), Vec::<String>::new());

    Ok(())
}

#[laravel::test]
async fn an_at_most_permission_compares_numbers_by_value(app: Application) -> laravel::Result<()> {
    let api = posts(&app, &[(Action::Create, ALL)]).await?;

    for action in [Action::Read, Action::Update, Action::Delete] {
        api.role
            .give_permission_to(
                &api.resource,
                action,
                crate::support::names(ALL),
                Some(json!([{ "field": "views", "operator": "lte", "value": 5000 }])),
                None,
                None,
            )
            .await?;
    }

    let mut paths = Vec::new();

    for (title, views) in [("fewer digits", 900), ("over the limit", 12000)] {
        let created = app
            .post("/v1/posts")
            .token(&api.token)
            .json(json!({ "data": { "type": "posts", "attributes": { "title": title, "views": views } } }))
            .header("content-type", JSON_API)
            .await;

        created.assert_created();
        paths.push(format!(
            "/v1/posts/{}",
            created.json()["data"]["id"].as_str().expect("id")
        ));
    }

    let (allowed, forbidden) = (&paths[0], &paths[1]);
    let rename = json!({ "data": { "type": "posts", "attributes": { "title": "renamed" } } });

    let listed = app.get("/v1/posts").token(&api.token).await;
    listed.assert_ok().assert_json_path("meta.total", 1);
    assert_eq!(titles(&listed), vec!["fewer digits"]);

    app.get(forbidden).token(&api.token).await.assert_not_found();
    app.patch(forbidden)
        .token(&api.token)
        .json(rename.clone())
        .header("content-type", JSON_API)
        .await
        .assert_not_found();
    app.delete(forbidden).token(&api.token).await.assert_not_found();

    app.get(allowed).token(&api.token).await.assert_ok();
    app.patch(allowed)
        .token(&api.token)
        .json(rename)
        .header("content-type", JSON_API)
        .await
        .assert_ok();
    app.delete(allowed).token(&api.token).await.assert_no_content();

    Ok(())
}

/// The titles a caller lists when a rule compares `views` with 5, over rows storing 5.0 and 7.
async fn titles_admitted_by(app: &Application, operator: &str) -> laravel::Result<Vec<String>> {
    let api = posts(app, &[(Action::Create, ALL)]).await?;

    api.role
        .give_permission_to(
            &api.resource,
            Action::Read,
            crate::support::names(ALL),
            Some(json!([{ "field": "views", "operator": operator, "value": 5 }])),
            None,
            None,
        )
        .await?;

    for (title, views) in [("five", json!(5.0)), ("seven", json!(7))] {
        app.post("/v1/posts")
            .token(&api.token)
            .json(json!({ "data": { "type": "posts", "attributes": { "title": title, "views": views } } }))
            .header("content-type", JSON_API)
            .await
            .assert_created();
    }

    let listed = app.get("/v1/posts").token(&api.token).await;
    listed.assert_ok();

    Ok(titles(&listed))
}

#[laravel::test]
async fn an_equals_permission_shows_the_same_number_written_differently(app: Application) -> laravel::Result<()> {
    assert_eq!(titles_admitted_by(&app, "eq").await?, ["five"]);

    Ok(())
}

#[laravel::test]
async fn a_not_equal_permission_hides_the_same_number_written_differently(app: Application) -> laravel::Result<()> {
    assert_eq!(titles_admitted_by(&app, "neq").await?, ["seven"]);

    Ok(())
}
