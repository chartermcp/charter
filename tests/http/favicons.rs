use laravel::testing::prelude::*;

#[laravel::test]
async fn pages_and_errors_include_charter_favicon_links(app: Application) {
    for path in ["/login", "/definitely-not-a-route"] {
        app.get(path)
            .await
            .assert_head()
            .link("icon", "/favicon.ico")
            .link("icon", "/favicon.svg")
            .link("apple-touch-icon", "/apple-touch-icon.png");
    }
}

#[laravel::test]
async fn favicon_assets_are_served_from_public(app: Application) {
    let svg = app.get("/favicon.svg").await;
    svg.assert_ok();
    assert!(svg.text().contains("#E5483B"));

    let ico = app.get("/favicon.ico").await;
    ico.assert_ok();
    assert!(ico.bytes().starts_with(b"\0\0\x01\0"));

    let touch = app.get("/apple-touch-icon.png").await;
    touch.assert_ok();
    assert!(touch.bytes().starts_with(b"\x89PNG\r\n\x1a\n"));
}
