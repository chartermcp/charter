use app::models::{Role, User};
use laravel::auth::social::{self, Provider};
use laravel::testing::prelude::*;

fn with_sso_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_AUTH_MODE", "sso")
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .with_env("CHARTER_DEFAULT_ROLE", "member")
        .create()
}

fn with_sso_no_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_AUTH_MODE", "sso")
        .with_env("CHARTER_ALLOW_SIGNUP", "false")
        .create()
}

#[laravel::test(app = with_sso_signup)]
async fn people_can_sign_up_with_google(app: Application) -> laravel::Result<()> {
    Role::factory().state(|role, _| role.name("member")).create().await?;

    let social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-123")
            .name("Taylor Otwell")
            .verified_email("taylor@laravel.com"),
    );

    app.get("/auth/google/redirect").await.assert_redirect();
    social.assert_redirected(Provider::GOOGLE);

    let response = app.get("/auth/google/callback").await;
    response.assert_redirect_to("/account");

    app.get("/account")
        .with_cookies_from(&response)
        .await
        .assert_ok()
        .assert_inertia()
        .component("account/Show");

    let user = User::query()
        .filter(User::email.eq("taylor@laravel.com"))
        .first_or_fail()
        .await?;
    assert_eq!(user.provider_id.as_deref(), Some("google-123"));
    assert!(user.has_role("member").await?);

    Ok(())
}

#[laravel::test(app = with_sso_no_signup)]
async fn sso_does_not_create_users_when_signups_are_off(app: Application) -> laravel::Result<()> {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-123")
            .name("Taylor Otwell")
            .verified_email("taylor@laravel.com"),
    );

    app.get("/auth/google/callback").await.assert_redirect_to("/login");

    assert!(
        User::query()
            .filter(User::email.eq("taylor@laravel.com"))
            .first()
            .await?
            .is_none()
    );

    Ok(())
}

#[laravel::test]
async fn login_page_renders_for_guests(app: Application) -> laravel::Result<()> {
    app.get("/login")
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/Login");

    Ok(())
}
