use app::models::Resource;
use laravel::testing::prelude::*;

#[laravel::test]
async fn listing_resources_prints_their_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let posts = Resource::factory()
        .state(|resource, _| resource.name("posts").description("Blog posts"))
        .create()
        .await?;
    let pages = Resource::factory()
        .disabled()
        .state(|resource, _| resource.name("pages").description("Static pages"))
        .create()
        .await?;

    // Act
    let result = app.command("resources:list").await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&posts.name)
        .assert_output_contains("Blog posts")
        .assert_output_contains(&posts.id.to_string())
        .assert_output_contains(&pages.name)
        .assert_output_contains("Static pages")
        .assert_output_contains(&pages.id.to_string());

    Ok(())
}

#[laravel::test]
async fn listing_resources_with_none_offers_to_create_one(app: Application) -> laravel::Result<()> {
    app.command("resources:list")
        .expects_confirmation("Create a new resource?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No resources found.");

    Ok(())
}
