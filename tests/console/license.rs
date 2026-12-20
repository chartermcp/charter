use laravel::http::client;
use laravel::testing::prelude::*;

fn public_licensed() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://charter.example.com"),
            ("CHARTER_BASE_URL", "https://charter.example.com"),
            ("CHARTER_LICENSE", "base64:test-license-token"),
            ("CHARTER_LICENSE_VERIFY_URL", "https://license.test/api/licenses/verify"),
        ])
        .create()
}

#[laravel::test]
async fn license_status_reports_a_private_testing_host(app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();

    app.command("license:status")
        .await
        .assert_successful()
        .assert_output_contains("private")
        .assert_output_contains("local")
        .assert_output_contains("no");

    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = public_licensed)]
async fn license_status_shows_a_cached_public_verification(app: Application) -> laravel::Result<()> {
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

    app.command("license:status")
        .await
        .assert_successful()
        .assert_output_contains("public")
        .assert_output_contains("licensed")
        .assert_output_contains("charter.example.com");

    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.url() == "https://license.test/api/licenses/verify"
            && request.data()["license"] == "base64:test-license-token"
            && request.data()["host"] == "charter.example.com"
    });

    app.command("license:status")
        .await
        .assert_successful()
        .assert_output_contains("licensed")
        .assert_output_contains("yes");

    http.assert_sent_count(1);

    Ok(())
}
