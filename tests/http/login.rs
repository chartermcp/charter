use app::models::{Role, User};
use laravel::testing::prelude::*;

async fn create_admin() -> laravel::Result<User> {
    let role = match Role::find_live_by_name("admin").await? {
        Some(role) => role,
        None => Role::factory().state(|role, _| role.name("admin")).create().await?,
    };
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    Ok(user)
}

#[laravel::test]
async fn login_returns_to_docs_when_intended_is_a_docs_path(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;

    let login = app
        .get("/login?intended=/docs/authentication/issue-token-from-session")
        .await;
    login.assert_ok();

    app.post("/login")
        .with_cookies_from(&login)
        .json(json!({ "email": admin.email, "password": "password" }))
        .await
        .assert_redirect_to("/docs/authentication/issue-token-from-session");

    app.get("/docs/authentication/issue-token-from-session")
        .await
        .assert_ok()
        .assert_inertia();

    Ok(())
}

#[laravel::test]
async fn login_ignores_an_intended_url_outside_docs(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;

    let login = app.get("/login?intended=https://evil.example/docs").await;
    login.assert_ok();

    app.post("/login")
        .with_cookies_from(&login)
        .json(json!({ "email": admin.email, "password": "password" }))
        .await
        .assert_redirect_to("/console");

    Ok(())
}

#[laravel::test]
async fn changing_your_email_on_the_account_page_clears_verification(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.patch("/account")
        .acting_as(&user)
        .form([("name", "Grace"), ("email", "grace@example.com")])
        .await
        .assert_redirect_to("/account");

    let user = User::find_or_fail(user.id).await?;
    assert_eq!(user.email, "grace@example.com");
    assert!(user.email_verified_at.is_none());

    Ok(())
}
