use app::models::User;
use laravel::testing::prelude::*;

#[laravel::test]
async fn unknown_web_route_renders_inertia_error_page_with_noindex(app: Application) {
    let response = app.get("/definitely-not-a-route").await;

    response.assert_not_found();
    response.assert_head().meta("robots", "noindex, follow");
    response
        .assert_inertia()
        .component("Error")
        .equals("error.status", 404)
        .equals("error.message", "Not Found");
}

#[laravel::test]
async fn non_admin_console_route_renders_403_inertia_error_with_clear_message(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let response = app.get("/console").acting_as(&user).await;

    response.assert_forbidden();
    response.assert_head().meta("robots", "noindex, follow");
    response
        .assert_inertia()
        .component("Error")
        .equals("error.status", 403)
        .equals("error.message", "Console access requires an administrator role.")
        .equals("auth.user.email", &user.email);

    Ok(())
}

#[laravel::test]
async fn json_requests_continue_receiving_json_errors(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/console")
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_forbidden()
        .assert_json_path("message", "Console access requires an administrator role.");

    Ok(())
}

#[laravel::test]
async fn web_login_throttle_keeps_a_browser_error_response(app: Application) -> laravel::Result<()> {
    for _ in 0..10 {
        app.post("/login")
            .form([("email", "nobody@example.com"), ("password", "wrong-password")])
            .await;
    }

    let response = app
        .post("/login")
        .form([("email", "nobody@example.com"), ("password", "wrong-password")])
        .await;

    response.assert_too_many_requests();
    assert_ne!(response.header("content-type"), Some("application/vnd.api+json"));

    Ok(())
}
