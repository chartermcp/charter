use app::models::User;
use laravel::testing::prelude::*;

use super::create_admin;

fn without_console() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_CONSOLE", "true")
        .create()
}

#[laravel::test(app = without_console)]
async fn console_routes_return_404_when_disabled(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    app.get("/console").acting_as(&admin).await.assert_not_found();
    app.get("/console/users").acting_as(&admin).await.assert_not_found();
    app.get("/console/permissions")
        .acting_as(&admin)
        .await
        .assert_not_found();
    app.get("/console/config").acting_as(&admin).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn guests_are_redirected_to_login(app: Application) -> laravel::Result<()> {
    app.get("/console").await.assert_redirect_to("/login");
    app.get("/console/users").await.assert_redirect_to("/login");
    app.get("/console/resources").await.assert_redirect_to("/login");

    Ok(())
}

#[laravel::test]
async fn non_admin_users_receive_403(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/console")
        .acting_as(&user)
        .await
        .assert_forbidden()
        .assert_inertia()
        .component("Error")
        .equals("error.status", 403)
        .equals("error.message", "Console access requires an administrator role.");
    app.get("/console/users").acting_as(&user).await.assert_forbidden();
    app.get("/console/fields").acting_as(&user).await.assert_forbidden();
    app.get("/console/resources").acting_as(&user).await.assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn admins_access_console_and_receive_shared_props(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    let dashboard = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    assert_eq!(dashboard.page().component, "console/dashboard/Index");
    dashboard
        .equals("console.adminRole", "admin")
        .equals("console.counts.resources", 0);

    let resources_empty = app
        .get("/console/resources")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();

    assert_eq!(resources_empty.page().component, "console/resources/Empty");

    Ok(())
}

#[laravel::test]
async fn password_login_redirects_admins_to_console_and_members_to_account(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let member = User::factory().create().await?;

    app.post("/login")
        .json(json!({ "email": admin.email, "password": "password" }))
        .await
        .assert_redirect_to("/console");

    app.post("/logout").await;

    app.post("/login")
        .json(json!({ "email": member.email, "password": "password" }))
        .await
        .assert_redirect_to("/account");

    Ok(())
}

#[laravel::test]
async fn member_login_after_console_redirects_to_account(app: Application) -> laravel::Result<()> {
    let member = User::factory().create().await?;

    let guest = app.get("/console").await;
    guest.assert_redirect_to("/login");

    app.post("/login")
        .with_cookies_from(&guest)
        .json(json!({ "email": member.email, "password": "password" }))
        .await
        .assert_redirect_to("/account");

    Ok(())
}

#[laravel::test]
async fn admin_login_after_console_redirects_to_console(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    let guest = app.get("/console").await;
    guest.assert_redirect_to("/login");

    app.post("/login")
        .with_cookies_from(&guest)
        .json(json!({ "email": admin.email, "password": "password" }))
        .await
        .assert_redirect_to("/console");

    Ok(())
}
