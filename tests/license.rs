use app::support::license::{self, LicenseStatus};
use laravel::cache;
use laravel::http::client;
use laravel::testing::prelude::*;

fn public_host() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://charter.example.com"),
            ("CHARTER_LICENSE", "base64:test-license-token"),
            ("CHARTER_LICENSE_VERIFY_URL", "https://license.test/api/licenses/verify"),
        ])
        .create()
}

#[test]
fn host_classification_marks_local_and_preview_names_private() {
    assert!(license::is_private_host("localhost"));
    assert!(license::is_private_host("127.0.0.1:8000"));
    assert!(license::is_private_host("charter"));
    assert!(license::is_private_host("api.test"));
    assert!(license::is_private_host("staging.example.com"));
    assert!(license::is_private_host("app.ddev.site"));
    assert!(license::is_private_host("xyz.ngrok.io"));
    assert!(!license::is_private_host("charter.example.com"));
    assert!(!license::is_private_host("charter.example.com:8000"));
    assert!(!license::is_private_host("chartermcp.com"));
}

#[laravel::test]
async fn testing_environment_keeps_a_public_host_header_private_on_the_default_app(_app: Application) {
    assert_eq!(
        license::classify_host("charter.example.com"),
        license::HostClass::Private
    );
}

#[laravel::test(app = public_host)]
async fn a_public_app_url_classifies_the_request_host_as_public(_app: Application) {
    assert_eq!(
        license::classify_host("charter.example.com"),
        license::HostClass::Public
    );
}

#[laravel::test(app = public_host)]
async fn a_successful_verification_is_cached_for_an_hour(app: Application) -> laravel::Result<()> {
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

    let first = license::report_for_host("charter.example.com").await;
    assert_eq!(first.status, LicenseStatus::Licensed);
    assert!(!first.nag);
    http.assert_sent_count(1);

    let second = license::report_for_host("charter.example.com").await;
    assert_eq!(second.status, LicenseStatus::Licensed);
    assert!(second.cached);
    http.assert_sent_count(1);

    app.travel(2.hours());

    let refreshed = license::report_for_host("charter.example.com").await;
    assert_eq!(refreshed.status, LicenseStatus::Licensed);
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = public_host)]
async fn a_failed_refresh_keeps_the_last_successful_valid_result(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with(
            "license.test/api/licenses/verify",
            client::sequence()
                .push(json!({
                    "valid": true,
                    "licensed_host": "charter.example.com",
                    "reason": "ok",
                }))
                .when_empty(client::failed_connection()),
        )
        .prevent_stray_requests();

    let licensed = license::report_for_host("charter.example.com").await;
    assert_eq!(licensed.status, LicenseStatus::Licensed);

    app.travel(2.hours());

    let kept = license::report_for_host("charter.example.com").await;
    assert_eq!(kept.status, LicenseStatus::Licensed);
    assert!(!kept.nag);
    assert!(kept.cached);
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = public_host)]
async fn an_unverified_public_host_nags_when_nothing_was_cached(_app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with("license.test/api/licenses/verify", client::failed_connection())
        .prevent_stray_requests();

    let report = license::report_for_host("charter.example.com").await;
    assert_eq!(report.status, LicenseStatus::Unverified);
    assert!(report.nag);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn private_hosts_never_read_or_write_the_license_cache(_app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();

    let report = license::report_for_host("localhost").await;
    assert_eq!(report.status, LicenseStatus::Local);
    assert!(!report.nag);
    http.assert_nothing_sent();
    assert!(!cache::has("charter:license:unused").await?);

    Ok(())
}
