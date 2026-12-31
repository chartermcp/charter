use app::models::{AccessToken, Role, User};
use app::support::tokens;
use laravel::testing::prelude::*;

#[laravel::test]
async fn an_issued_token_authenticates_with_the_users_roles(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    user.assign_role(&editor).await?;

    let issued = tokens::issue(&user, "ci", Some(3600)).await?;
    let principal = tokens::authenticate(&issued.token).await?.expect("valid token");

    assert_eq!(principal.user_id, user.id);
    assert_eq!(principal.token_id, issued.record.id);
    assert_eq!(principal.roles.len(), 1);
    assert_eq!(principal.roles[0].name, "editor");

    Ok(())
}

#[laravel::test]
async fn a_revoked_token_stops_authenticating_even_when_cached(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = tokens::issue(&user, "ci", Some(3600)).await?;

    assert!(tokens::authenticate(&issued.token).await?.is_some());

    tokens::revoke(issued.record.id).await?;

    assert!(tokens::authenticate(&issued.token).await?.is_none());
    assert!(AccessToken::query().first_or_fail().await?.revoked_at.is_some());

    Ok(())
}

#[laravel::test]
async fn a_tampered_token_is_rejected(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = tokens::issue(&user, "ci", Some(3600)).await?;

    let mut forged = issued.token.clone();
    forged.push('x');

    assert!(tokens::authenticate(&forged).await?.is_none());
    assert!(tokens::authenticate("not-a-token").await?.is_none());

    Ok(())
}

#[laravel::test]
async fn role_changes_reach_cached_tokens(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let issued = tokens::issue(&user, "ci", Some(3600)).await?;

    assert!(
        tokens::authenticate(&issued.token)
            .await?
            .expect("valid")
            .roles
            .is_empty()
    );

    user.assign_role(&editor).await?;

    assert_eq!(
        tokens::authenticate(&issued.token).await?.expect("valid").roles.len(),
        1
    );

    Ok(())
}

#[laravel::test]
async fn credentials_are_exchanged_for_a_token_that_can_be_revoked(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/api/auth/token")
        .json(json!({ "email": user.email, "password": "wrong" }))
        .await
        .assert_unauthorized();

    let issued = app
        .post("/api/auth/token")
        .json(json!({ "email": user.email, "password": "password", "name": "laptop" }))
        .await;
    issued.assert_created().assert_json(json!({ "token_type": "Bearer" }));

    let token = issued.json()["access_token"].as_str().expect("token").to_string();

    app.get("/v1/anything").token(&token).await.assert_not_found();

    app.delete("/api/auth/token").token(&token).await.assert_no_content();
    app.get("/v1/anything").token(&token).await.assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn token_issue_reports_only_the_missing_credential(app: Application) -> laravel::Result<()> {
    let email_only = app
        .post("/api/auth/token")
        .json(json!({ "email": "member@example.com" }))
        .await;
    email_only
        .assert_unprocessable()
        .assert_json(json!({ "errors": [{ "code": "required", "detail": "password is required" }] }));
    assert_eq!(email_only.json()["errors"].as_array().map(Vec::len), Some(1));

    let password_only = app
        .post("/api/auth/token")
        .json(json!({ "password": "password" }))
        .await;
    password_only
        .assert_unprocessable()
        .assert_json(json!({ "errors": [{ "code": "required", "detail": "email is required" }] }));
    assert_eq!(password_only.json()["errors"].as_array().map(Vec::len), Some(1));

    let empty = app.post("/api/auth/token").json(json!({})).await;
    empty.assert_unprocessable().assert_json_count_at("errors", 2);
    empty.assert_json(json!({
        "errors": [
            { "detail": "email is required" },
            { "detail": "password is required" },
        ]
    }));

    Ok(())
}

#[laravel::test]
async fn token_issue_requires_a_json_content_type(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let body = json!({ "email": user.email, "password": "password" }).to_string();

    app.post("/api/auth/token")
        .body(body.clone())
        .await
        .assert_unsupported_media_type()
        .assert_header("content-type", "application/vnd.api+json")
        .assert_json(json!({
            "errors": [{ "status": "415", "code": "unsupported_media_type" }]
        }));

    app.post("/api/auth/token")
        .header("content-type", "text/plain")
        .body(body)
        .await
        .assert_unsupported_media_type()
        .assert_json(json!({
            "errors": [{ "status": "415", "code": "unsupported_media_type" }]
        }));

    Ok(())
}

#[laravel::test]
async fn token_issue_throttle_returns_json_api_errors(app: Application) -> laravel::Result<()> {
    for _ in 0..10 {
        app.post("/api/auth/token").json(json!({})).await.assert_unprocessable();
    }

    app.post("/api/auth/token")
        .json(json!({}))
        .await
        .assert_too_many_requests()
        .assert_header("content-type", "application/vnd.api+json")
        .assert_header_present("retry-after")
        .assert_json(json!({
            "errors": [{ "status": "429", "code": "too_many_requests" }]
        }));

    Ok(())
}

#[laravel::test]
async fn a_token_needs_a_positive_lifetime(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    assert!(tokens::issue(&user, "ci", Some(0)).await.is_err());
    assert!(tokens::issue(&user, "ci", Some(-60)).await.is_err());

    Ok(())
}
