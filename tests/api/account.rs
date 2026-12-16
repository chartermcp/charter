use app::models::{Role, User};
use laravel::testing::prelude::*;

fn with_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .with_env("CHARTER_AUTH_MODE", "password")
        .create()
}

fn with_sso() -> Application {
    app::testing::configure()
        .with_env("CHARTER_AUTH_MODE", "sso")
        .create()
}

fn with_signup_and_default_role() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .with_env("CHARTER_DEFAULT_ROLE", "member")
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
    Role::factory()
        .state(|role, _| role.name("member"))
        .create()
        .await?;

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
