use laravel::http::client;
use laravel::testing::prelude::*;

#[laravel::test]
async fn version_reports_when_this_prerelease_is_current(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with(
            "api.github.com/repos/chartermcp/charter/releases",
            json!([{
                "tag_name": "v1.0.0-rc.1",
                "html_url": "https://github.com/chartermcp/charter/releases/tag/v1.0.0-rc.1",
                "draft": false,
                "prerelease": true,
            }]),
        )
        .prevent_stray_requests();

    app.command("version")
        .await
        .assert_successful()
        .assert_output_contains("charter 1.0.0-rc.1")
        .assert_output_contains("This is the latest release.");

    http.assert_sent(|request| request.url().contains("/repos/chartermcp/charter/releases"));
    http.assert_not_sent(|request| request.url().contains("/releases/latest"));

    Ok(())
}

#[laravel::test]
async fn version_reports_a_newer_prerelease(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with(
            "api.github.com/repos/chartermcp/charter/releases",
            json!([{
                "tag_name": "v1.0.0-rc.2",
                "html_url": "https://github.com/chartermcp/charter/releases/tag/v1.0.0-rc.2",
                "draft": false,
                "prerelease": true,
            }]),
        )
        .prevent_stray_requests();

    app.command("version")
        .await
        .assert_successful()
        .assert_output_contains("charter 1.0.0-rc.1")
        .assert_output_contains("A newer release is available: 1.0.0-rc.2")
        .assert_output_contains("https://github.com/chartermcp/charter/releases/tag/v1.0.0-rc.2");

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn version_json_includes_the_latest_release(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with(
            "api.github.com/repos/chartermcp/charter/releases",
            json!([{
                "tag_name": "v1.0.0",
                "html_url": "https://github.com/chartermcp/charter/releases/tag/v1.0.0",
                "draft": false,
                "prerelease": false,
            }]),
        )
        .prevent_stray_requests();

    let result = app.command("version --json").await;
    result.assert_successful();

    let body: serde_json::Value = serde_json::from_str(result.output().trim())?;
    assert_eq!(body["version"], "1.0.0-rc.1");
    assert_eq!(body["latest"], "1.0.0");
    assert_eq!(body["update_available"], true);
    assert_eq!(body["url"], "https://github.com/chartermcp/charter/releases/tag/v1.0.0");
    assert!(body["error"].is_null());

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn version_warns_and_succeeds_when_github_is_unreachable(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with("api.github.com/*", client::failed_connection())
        .prevent_stray_requests();

    app.command("version")
        .await
        .assert_successful()
        .assert_output_contains("charter 1.0.0-rc.1")
        .assert_error_output_contains("Could not check GitHub Releases");

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn version_json_reports_a_github_failure_without_failing(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("api.github.com/*", 503).prevent_stray_requests();

    let result = app.command("version --json").await;
    result.assert_successful();

    let body: serde_json::Value = serde_json::from_str(result.output().trim())?;
    assert_eq!(body["version"], "1.0.0-rc.1");
    assert!(body["latest"].is_null());
    assert!(body["update_available"].is_null());
    assert!(body["error"].as_str().is_some_and(|error| error.contains("503")));

    http.assert_sent_count(1);

    Ok(())
}
