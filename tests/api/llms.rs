use app::models::{Field, Resource, ResourceField};
use laravel::model::joined;
use laravel::testing::prelude::*;

fn without_llms() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_LLMS", "true")
        .create()
}

fn without_docs() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_DOCS", "true")
        .create()
}

fn without_openapi() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_OPENAPI", "true")
        .create()
}

fn with_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .create()
}

fn with_sso() -> Application {
    app::testing::configure().with_env("CHARTER_AUTH_MODE", "sso").create()
}

fn with_title_and_summary() -> Application {
    app::testing::configure()
        .with_env("CHARTER_LLMS_TITLE", "Acme API")
        .with_env("CHARTER_LLMS_SUMMARY", "Records for the Acme warehouse.")
        .create()
}

fn with_base_url() -> Application {
    app::testing::configure()
        .with_env("CHARTER_BASE_URL", "https://api.example.com")
        .create()
}

fn without_docs_cache() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DOCS_CACHE_TTL", "0")
        .create()
}

#[laravel::test]
async fn an_empty_registry_still_serves_the_index(app: Application) {
    let response = app.get("/llms.txt").await;

    response
        .assert_ok()
        .assert_header("content-type", "text/markdown; charset=utf-8")
        .assert_header_contains("link", "rel=\"describedby\"");
    let body = response.text();
    assert!(body.starts_with("# "), "{body}");
    assert!(body.contains("\n> "), "{body}");
    assert!(body.contains("Base URL: http://localhost:8000/"), "{body}");
    assert!(body.contains("[OpenAPI JSON](openapi.json)"), "{body}");
    assert!(body.contains("[Authentication](docs/authentication.md)"), "{body}");
    assert!(body.contains("[Errors](docs/errors.md)"), "{body}");
    assert!(body.contains("[Full Markdown reference](llms-full.txt)"), "{body}");
    assert!(!body.contains("## Resources"), "{body}");
}

#[laravel::test]
async fn the_index_lists_enabled_resources(app: Application) -> laravel::Result<()> {
    seed().await?;

    let body = app.get("/llms.txt").await.assert_ok().text();

    assert!(body.contains("[Posts](docs/posts.md): Blog posts"), "{body}");
    assert!(body.contains("[Pages](docs/pages.md):"), "{body}");
    assert!(body.contains("Read-only."), "{body}");
    assert!(!body.contains("drafts"), "{body}");
    assert!(!body.contains("/console"), "{body}");
    assert!(!body.contains("/login"), "{body}");

    Ok(())
}

#[laravel::test(app = with_base_url)]
async fn the_index_uses_the_configured_base_url(app: Application) {
    let body = app.get("/llms.txt").await.assert_ok().text();
    assert!(body.contains("Base URL: https://api.example.com/"), "{body}");
}

#[laravel::test(app = with_title_and_summary)]
async fn title_and_summary_overrides_keep_generated_links(app: Application) -> laravel::Result<()> {
    seed().await?;

    let body = app.get("/llms.txt").await.assert_ok().text();

    assert!(body.starts_with("# Acme API\n"), "{body}");
    assert!(body.contains("> Records for the Acme warehouse."), "{body}");
    assert!(body.contains("[Posts](docs/posts.md): Blog posts"), "{body}");

    Ok(())
}

#[laravel::test]
async fn path_overrides_replace_the_generated_files(_app: Application) -> laravel::Result<()> {
    let directory = tempfile::tempdir().expect("temp dir");
    let index = directory.path().join("llms.txt");
    let full = directory.path().join("llms-full.txt");
    std::fs::write(&index, "# Custom index\n\n> Operator copy.\n").expect("write index");
    std::fs::write(&full, "# Custom full\n").expect("write full");

    let app = app::testing::configure()
        .with_env("CHARTER_LLMS_PATH", index.to_str().expect("index path"))
        .with_env("CHARTER_LLMS_FULL_PATH", full.to_str().expect("full path"))
        .create();

    let index_body = app.get("/llms.txt").await.assert_ok().text();
    let full_body = app.get("/llms-full.txt").await.assert_ok().text();
    assert_eq!(index_body, "# Custom index\n\n> Operator copy.\n");
    assert_eq!(full_body, "# Custom full\n");

    Ok(())
}

#[laravel::test]
async fn a_missing_override_file_is_an_error(_app: Application) {
    let app = app::testing::configure()
        .with_env("CHARTER_LLMS_PATH", "/tmp/charter-missing-llms.txt")
        .create();

    app.get("/llms.txt").await.assert_server_error();
}

#[laravel::test]
async fn markdown_twins_and_the_full_guide_cover_resources(app: Application) -> laravel::Result<()> {
    seed().await?;

    let index = app.get("/docs.md").await;
    index
        .assert_ok()
        .assert_header("content-type", "text/markdown; charset=utf-8")
        .assert_header_contains("link", "</docs/index.md>; rel=\"alternate\"");
    assert!(index.text().contains("[Posts](/docs/posts.md)"), "{}", index.text());

    let resource = app.get("/docs/posts.md").await.assert_ok().text();
    assert!(resource.contains("# Posts"), "{resource}");
    assert!(resource.contains("`/v1/posts`"), "{resource}");
    assert!(resource.contains("[List](/docs/posts/list.md)"), "{resource}");

    let action = app.get("/docs/posts/list.md").await.assert_ok().text();
    assert!(action.contains("`GET /v1/posts`"), "{action}");
    assert!(action.contains("curl -X GET"), "{action}");

    let errors = app.get("/docs/errors.md").await.assert_ok().text();
    assert!(errors.contains("# Errors"), "{errors}");
    assert!(errors.contains("## 401 Unauthorized"), "{errors}");

    let full = app.get("/llms-full.txt").await.assert_ok().text();
    assert!(full.contains("/v1/posts"), "{full}");
    assert!(full.contains("## Overview") || full.contains("# Overview"), "{full}");
    assert!(full.contains("curl -X GET"), "{full}");

    app.get("/docs/index.md").await.assert_ok();
    app.get("/docs/authentication.md").await.assert_ok();
    app.get("/docs/authentication/issue-token.md").await.assert_ok();

    let missing = app.get("/docs/nope.md").await;
    missing
        .assert_not_found()
        .assert_header("content-type", "text/markdown; charset=utf-8")
        .assert_header_contains("link", "rel=\"describedby\"");
    assert!(missing.text().contains("# Not found"), "{}", missing.text());

    app.get("/docs/posts.md")
        .await
        .assert_ok()
        .assert_header_missing("set-cookie");

    Ok(())
}

#[laravel::test(app = with_signup)]
async fn signup_links_appear_when_signup_is_open(app: Application) {
    let user = app.get("/docs/user.md").await.assert_ok().text();
    assert!(user.contains("sign-up.md"), "{user}");

    let full = app.get("/llms-full.txt").await.assert_ok().text();
    assert!(full.contains("/api/users"), "{full}");
}

#[laravel::test(app = with_sso)]
async fn sso_docs_omit_password_token_issue(app: Application) {
    let body = app.get("/llms.txt").await.assert_ok().text();
    assert!(body.contains("Password login is disabled"), "{body}");
    assert!(!body.contains("POST /api/auth/token`"), "{body}");

    let auth = app.get("/docs/authentication.md").await.assert_ok().text();
    assert!(auth.contains("issue-token-from-session.md"), "{auth}");
    assert!(!auth.contains("issue-token.md):"), "{auth}");
}

#[laravel::test(app = without_llms)]
async fn llms_routes_are_off_when_disabled(app: Application) {
    app.get("/llms.txt").await.assert_not_found();
    app.get("/llms-full.txt").await.assert_not_found();
    app.get("/docs.md").await.assert_not_found();
    app.get("/docs/index.md").await.assert_not_found();
    app.get("/docs/errors.md").await.assert_not_found();
    app.get("/docs/posts.md").await.assert_not_found();
}

#[laravel::test(app = without_docs)]
async fn llms_still_serves_when_html_docs_are_disabled(app: Application) -> laravel::Result<()> {
    seed().await?;

    app.get("/docs").await.assert_not_found();

    let body = app.get("/llms.txt").await.assert_ok().text();
    assert!(body.contains("[Posts](docs/posts.md): Blog posts"), "{body}");
    assert!(!body.contains("[HTML docs](docs)"), "{body}");

    let resource = app.get("/docs/posts.md").await.assert_ok().text();
    assert!(resource.contains("# Posts"), "{resource}");

    Ok(())
}

#[laravel::test(app = without_openapi)]
async fn generated_files_omit_openapi_when_it_is_disabled(app: Application) {
    let body = app.get("/llms.txt").await.assert_ok().text();
    assert!(!body.contains("openapi.json"), "{body}");
    assert!(!body.contains("openapi.yaml"), "{body}");
    assert!(body.contains("llms-full.txt"), "{body}");
}

#[laravel::test]
async fn generated_docs_are_cached_and_refresh_after_a_schema_change(app: Application) -> laravel::Result<()> {
    seed().await?;

    let first = app.get("/llms.txt").await;
    first.assert_ok().assert_header("cache-control", "public, max-age=30");
    assert!(first.text().contains("Blog posts"), "{}", first.text());
    let markdown = app.get("/docs/posts.md").await.assert_ok().text();
    assert!(markdown.contains("Blog posts"), "{markdown}");

    let cached = app.get("/llms.txt").await.assert_ok().text();
    assert_eq!(cached, first.text());
    let cached_markdown = app.get("/docs/posts.md").await.assert_ok().text();
    assert_eq!(cached_markdown, markdown);

    let mut posts = Resource::find_live_by_name_or_fail("posts").await?;
    laravel::model::update!(posts {
        description: Some("Updated posts".to_string()),
    })
    .await?;

    let fresh = app.get("/llms.txt").await.assert_ok().text();
    assert!(fresh.contains("Updated posts"), "{fresh}");
    let fresh_markdown = app.get("/docs/posts.md").await.assert_ok().text();
    assert!(fresh_markdown.contains("Updated posts"), "{fresh_markdown}");

    app.travel(31.seconds());

    let expired = app.get("/llms.txt").await.assert_ok().text();
    assert!(expired.contains("Updated posts"), "{expired}");

    Ok(())
}

#[laravel::test(app = without_docs_cache)]
async fn a_zero_docs_cache_ttl_renders_schema_changes_immediately(app: Application) -> laravel::Result<()> {
    seed().await?;

    let first = app.get("/llms.txt").await;
    first.assert_ok().assert_header_missing("cache-control");
    assert!(first.text().contains("Blog posts"), "{}", first.text());

    let mut posts = Resource::find_live_by_name_or_fail("posts").await?;
    laravel::model::update!(posts {
        description: Some("Updated posts".to_string()),
    })
    .await?;

    let fresh = app.get("/llms.txt").await.assert_ok().text();
    assert!(fresh.contains("Updated posts"), "{fresh}");

    Ok(())
}

#[laravel::test]
async fn html_docs_advertise_the_markdown_alternate(app: Application) {
    let response = app.get("/docs").await;
    response.assert_ok();
    response.assert_header_contains("link", "rel=\"describedby\"");
    response.assert_header_contains("link", "</docs/index.md>; rel=\"alternate\"");
    response
        .assert_head()
        .link("describedby", "/llms.txt")
        .link("alternate", "/docs/index.md");
}

async fn seed() -> laravel::Result<()> {
    let posts = Resource::factory()
        .state(|resource, _| resource.name("posts").description("Blog posts"))
        .create()
        .await?;
    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    posts
        .fields()
        .attach((
            &title,
            joined!(ResourceField {
                required: true,
                sortable: true,
                searchable: true,
                unique: false,
                default_value: None,
                validations: None,
                generated_from: None,
                section: None,
                position: None,
            }),
        ))
        .await?;

    Resource::factory()
        .disabled()
        .state(|resource, _| resource.name("drafts"))
        .create()
        .await?;
    Resource::factory()
        .read_only()
        .state(|resource, _| resource.name("pages").description("Static pages"))
        .create()
        .await?;

    Ok(())
}
