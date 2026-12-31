use app::models::User;
use app::support::tokens;
use laravel::auth::social::{self, Provider};
use laravel::testing::prelude::*;

use crate::support;

fn with_sso_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_AUTH_MODE", "sso")
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .with_env("CHARTER_DEFAULT_ROLE", "member")
        .seed_once(support::member_default_role)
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

#[laravel::test(app = with_sso_no_signup)]
async fn claiming_an_unverified_account_replaces_its_provider_and_ends_its_access(
    app: Application,
) -> laravel::Result<()> {
    let _social = social::fake()
        .with(
            Provider::GITHUB,
            social::User::fake("github-1").verified_email("mallory@example.com"),
        )
        .with(
            Provider::GOOGLE,
            social::User::fake("google-1").verified_email("victim@example.com"),
        );
    let user = User::factory()
        .state(|user, _| {
            user.email("mallory@example.com")
                .password(None::<laravel::hash::PasswordHash>)
                .provider(Provider::GITHUB)
                .provider_id("github-1")
        })
        .create()
        .await?;
    let earlier = app.get("/auth/github/callback").await;
    earlier.assert_redirect_to("/account");
    let token = tokens::issue(&user, "earlier", Some(3600)).await?.token;
    app.get("/api/user").token(&token).await.assert_ok();

    app.patch("/account")
        .with_cookies_from(&earlier)
        .form([("name", "Mallory"), ("email", "victim@example.com")])
        .await
        .assert_redirect_to("/account");
    let claimed = app.get("/auth/google/callback").await;
    claimed.assert_redirect_to("/account");

    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.provider, Some(Provider::GOOGLE));
    assert_eq!(user.provider_id.as_deref(), Some("google-1"));
    assert!(user.email_verified_at.is_some());
    app.get("/api/user").token(&token).await.assert_unauthorized();
    app.get("/account")
        .with_cookies_from(&earlier)
        .await
        .assert_redirect_to("/login");
    app.get("/auth/github/callback").await.assert_redirect_to("/login");
    app.get("/account").with_cookies_from(&claimed).await.assert_ok();

    Ok(())
}

#[laravel::test(app = with_sso_no_signup)]
async fn social_login_matches_emails_regardless_of_case(app: Application) -> laravel::Result<()> {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-123").verified_email("Taylor@Laravel.com"),
    );
    let user = User::factory()
        .state(|user, _| user.email("TAYLOR@laravel.com"))
        .create()
        .await?;

    app.get("/auth/google/callback").await.assert_redirect_to("/account");

    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.provider_id.as_deref(), Some("google-123"));

    Ok(())
}

#[laravel::test(app = with_sso_signup)]
async fn social_signup_stores_a_normalized_email(app: Application) -> laravel::Result<()> {
    let _social = social::fake().with(
        Provider::GOOGLE,
        social::User::fake("google-123").verified_email("Taylor@Laravel.com"),
    );

    app.get("/auth/google/callback").await.assert_redirect_to("/account");

    let user = User::query()
        .filter(User::provider_id.eq("google-123"))
        .first_or_fail()
        .await?;
    assert_eq!(user.email, "taylor@laravel.com");

    Ok(())
}
