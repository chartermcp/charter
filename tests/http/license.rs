use app::models::{Role, User};
use laravel::http::client;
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

fn public_host() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://charter.example.com"),
            ("CHARTER_LICENSE", "base64:test-license-token"),
            ("CHARTER_LICENSE_VERIFY_URL", "https://license.test/api/licenses/verify"),
        ])
        .create()
}

fn public_host_without_license() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://charter.example.com"),
            ("CHARTER_LICENSE", ""),
            ("CHARTER_LICENSE_VERIFY_URL", "https://license.test/api/licenses/verify"),
        ])
        .create()
}

#[laravel::test]
async fn a_private_host_does_not_call_the_license_endpoint(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;
    let http = client::fake().prevent_stray_requests();

    app.get("/console")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console.license.status", "local")
        .equals("console.license.nag", false);
    app.get("/up").await.assert_ok();

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = public_host_without_license)]
async fn a_public_unlicensed_host_still_serves_http_and_nags_the_console(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;
    let http = client::fake().prevent_stray_requests();

    app.get("/up").await.assert_ok();
    app.get("/docs").await.assert_ok();

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();
    page.equals("console.license.status", "missing")
        .equals("console.license.nag", true)
        .equals("console.license.host", "charter.example.com");
    let message = page.page().props["console"]["license"]["message"]
        .as_str()
        .expect("license warning message");
    assert!(message.contains("CHARTER_LICENSE"));
    assert!(message.contains("chartermcp.com"));

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = public_host)]
async fn a_public_host_verifies_the_license_with_the_supporting_site(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;
    let http = client::fake()
        .with(
            "license.test/api/licenses/verify",
            json!({
                "valid": true,
                "licensed_host": "charter.example.com",
                "reason": "ok",
            }),
        )
        .prevent_stray_requests();

    app.get("/up").await.assert_ok();

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();
    page.equals("console.license.status", "licensed")
        .equals("console.license.nag", false)
        .equals("console.license.message", serde_json::Value::Null)
        .equals("console.license.host", "charter.example.com");

    http.assert_sent(|request| {
        request.url() == "https://license.test/api/licenses/verify"
            && request.data()["license"] == "base64:test-license-token"
            && request.data()["host"] == "charter.example.com"
            && request.data()["version"].as_str().is_some()
    });

    Ok(())
}

#[laravel::test(app = public_host)]
async fn a_wrong_host_response_nags_without_refusing_the_console(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;
    let http = client::fake()
        .with(
            "license.test/api/licenses/verify",
            json!({
                "valid": false,
                "licensed_host": "other.example.com",
                "reason": "wrong_host",
            }),
        )
        .prevent_stray_requests();

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();
    page.equals("console.license.status", "wrongHost")
        .equals("console.license.nag", true);

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = public_host)]
async fn a_cached_valid_license_survives_a_failed_refresh(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;
    let http = client::fake()
        .with(
            "license.test/api/licenses/verify",
            client::sequence()
                .push(json!({
                    "valid": true,
                    "licensed_host": "charter.example.com",
                    "reason": "ok",
                }))
                .push(client::failed_connection()),
        )
        .prevent_stray_requests();

    app.get("/console")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console.license.status", "licensed")
        .equals("console.license.nag", false);

    app.travel(2.hours());

    app.get("/console")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console.license.status", "licensed")
        .equals("console.license.nag", false);

    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = public_host)]
async fn a_subdomain_of_the_licensed_host_counts_as_licensed(app: Application) -> laravel::Result<()> {
    let admin = create_admin().await?;
    let http = client::fake()
        .with(
            "license.test/api/licenses/verify",
            json!({
                "valid": true,
                "licensed_host": "example.com",
                "reason": "ok",
            }),
        )
        .prevent_stray_requests();

    app.get("/console")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("console.license.status", "licensed")
        .equals("console.license.nag", false);

    http.assert_sent_count(1);

    Ok(())
}
