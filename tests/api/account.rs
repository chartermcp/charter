use app::models::{Role, User};
use laravel::testing::prelude::*;

use crate::support;

fn with_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .with_env("CHARTER_AUTH_MODE", "password")
        .create()
}

fn with_sso() -> Application {
    app::testing::configure().with_env("CHARTER_AUTH_MODE", "sso").create()
}

fn with_signup_and_default_role() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .with_env("CHARTER_DEFAULT_ROLE", "member")
        .seed_once(support::member_default_role)
        .create()
}

#[laravel::test]
async fn signup_is_disabled_by_default(app: Application) -> laravel::Result<()> {
    app.post("/api/users")
        .json(json!({
            "name": "Ada",
            "email": "ada@example.com",
            "password": "correct-horse",
        }))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test(app = with_signup)]
async fn users_can_sign_up_when_enabled(app: Application) -> laravel::Result<()> {
    let response = app
        .post("/api/users")
        .json(json!({
            "name": "Ada",
            "email": "Ada@Example.com",
            "password": "correct-horse",
        }))
        .await;

    response.assert_created();
    assert_eq!(response.json()["email"], "ada@example.com");

    let user = User::query()
        .filter(User::email.eq("ada@example.com"))
        .first_or_fail()
        .await?;
    assert!(user.password.is_some());

    Ok(())
}

#[laravel::test(app = with_signup_and_default_role)]
async fn signup_assigns_the_default_role(app: Application) -> laravel::Result<()> {
    app.post("/api/users")
        .json(json!({
            "name": "Ada",
            "email": "ada@example.com",
            "password": "correct-horse",
        }))
        .await
        .assert_created();

    let user = User::query()
        .filter(User::email.eq("ada@example.com"))
        .first_or_fail()
        .await?;
    assert!(user.has_role("member").await?);

    Ok(())
}

#[laravel::test(app = with_signup_and_default_role)]
async fn default_role_migration_creates_configured_role_for_first_signup(app: Application) -> laravel::Result<()> {
    // Re-run the default-role migration from a clean slate inside this test's transaction.
    laravel::db::query!("DELETE FROM _roles WHERE name = 'member'")
        .statement()
        .await?;
    laravel::db::query!("DELETE FROM migrations WHERE migration = '2026_12_18_124500_create_default_role'")
        .statement()
        .await?;

    assert_eq!(laravel::db::migrate().await?, 1);
    let created = Role::find_live_by_name("member").await?;
    assert!(created.is_some());

    // Running it again when the role already exists is a no-op.
    laravel::db::query!("DELETE FROM migrations WHERE migration = '2026_12_18_124500_create_default_role'")
        .statement()
        .await?;
    assert_eq!(laravel::db::migrate().await?, 1);
    assert_eq!(Role::query().filter(Role::name.eq("member")).count().await?, 1);

    app.post("/register")
        .form([
            ("name", "Ada"),
            ("email", "first@example.com"),
            ("password", "correct-horse"),
        ])
        .await
        .assert_redirect_to("/account");

    let user = User::query()
        .filter(User::email.eq("first@example.com"))
        .first_or_fail()
        .await?;
    assert!(user.has_role("member").await?);

    Ok(())
}

#[laravel::test]
async fn default_role_migration_is_a_noop_when_unset(_app: Application) -> laravel::Result<()> {
    let before = Role::all_live().await?.len();
    laravel::db::query!("DELETE FROM migrations WHERE migration = '2026_12_18_124500_create_default_role'")
        .statement()
        .await?;

    assert_eq!(laravel::db::migrate().await?, 1);
    assert_eq!(Role::all_live().await?.len(), before);

    Ok(())
}

#[laravel::test(app = with_sso)]
async fn password_token_issue_is_hidden_in_sso_mode(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/api/auth/token")
        .json(json!({
            "email": user.email,
            "password": "password",
        }))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn authenticated_users_can_update_their_profile(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = app
        .post("/api/auth/token")
        .json(json!({
            "email": user.email,
            "password": "password",
            "name": "laptop",
        }))
        .await;
    issued.assert_created();
    let token = issued.json()["access_token"].as_str().unwrap().to_string();

    let updated = app
        .patch("/api/user")
        .token(&token)
        .json(json!({ "name": "Ada Lovelace" }))
        .await;
    updated.assert_ok();
    assert_eq!(updated.json()["name"], "Ada Lovelace");

    app.put("/api/user/password")
        .token(&token)
        .json(json!({
            "current_password": "password",
            "password": "brand-new-pass",
        }))
        .await
        .assert_no_content();

    app.post("/api/auth/token")
        .json(json!({
            "email": user.email,
            "password": "brand-new-pass",
        }))
        .await
        .assert_created();

    Ok(())
}

#[laravel::test]
async fn wrong_current_password_is_a_validation_error(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = app
        .post("/api/auth/token")
        .json(json!({
            "email": user.email,
            "password": "password",
        }))
        .await;
    issued.assert_created();
    let token = issued.json()["access_token"].as_str().unwrap().to_string();

    app.put("/api/user/password")
        .token(&token)
        .json(json!({
            "current_password": "wrong-password",
            "password": "brand-new-pass",
        }))
        .await
        .assert_unprocessable()
        .assert_header("content-type", "application/vnd.api+json")
        .assert_json(json!({
            "errors": [{
                "status": "422",
                "code": "invalid",
                "detail": "current password is incorrect",
                "source": { "pointer": "/current_password" },
            }]
        }));

    app.get("/api/user").token(&token).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn account_writes_require_a_json_content_type(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let issued = app
        .post("/api/auth/token")
        .json(json!({
            "email": user.email,
            "password": "password",
        }))
        .await;
    issued.assert_created();
    let token = issued.json()["access_token"].as_str().unwrap().to_string();

    app.put("/api/user/password")
        .token(&token)
        .body(r#"{"current_password":"password","password":"brand-new-pass"}"#)
        .await
        .assert_unsupported_media_type()
        .assert_header("content-type", "application/vnd.api+json")
        .assert_json(json!({
            "errors": [{ "status": "415", "code": "unsupported_media_type" }]
        }));

    app.patch("/api/user")
        .token(&token)
        .header("content-type", "text/plain")
        .body(r#"{"name":"Ada Lovelace"}"#)
        .await
        .assert_unsupported_media_type();

    app.patch("/api/user")
        .token(&token)
        .header("content-type", "application/vnd.api+json")
        .body(r#"{"name":"Ada Lovelace"}"#)
        .await
        .assert_unsupported_media_type();

    Ok(())
}

#[laravel::test]
async fn changing_your_own_email_clears_verification(app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let token = app::support::tokens::issue(&user, "test", Some(3600)).await?.token;

    let renamed = app
        .patch("/api/user")
        .token(&token)
        .json(json!({ "name": "Ada Lovelace", "email": "ADA@example.com" }))
        .await;
    renamed.assert_ok();
    assert!(!renamed.json()["email_verified_at"].is_null());

    let moved = app
        .patch("/api/user")
        .token(&token)
        .json(json!({ "email": "grace@example.com" }))
        .await;
    moved.assert_ok();
    assert!(moved.json()["email_verified_at"].is_null());

    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.email, "grace@example.com");
    assert!(user.email_verified_at.is_none());

    Ok(())
}
