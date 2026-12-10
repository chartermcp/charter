use app::models::Resource;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn viewing_a_resource_by_id_prints_its_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts").description("Blog posts"))
        .create()
        .await?;

    // Act
    let result = app.command(&format!("resources:view {}", resource.id)).await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&resource.name)
        .assert_output_contains("Blog posts")
        .assert_output_contains(&resource.id.to_string())
        .assert_output_contains("Yes");

    Ok(())
}

#[laravel::test]
async fn viewing_a_resource_via_prompt_prints_its_details(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("pages").description("Static pages"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);

    // Act
    let result = app
        .command("resources:view")
        .expects_question("Which resource would you like to view?", &label)
        .await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&resource.name)
        .assert_output_contains("Static pages")
        .assert_output_contains(&resource.id.to_string());

    Ok(())
}

#[laravel::test]
async fn viewing_with_no_resources_reports_an_error(app: Application) -> laravel::Result<()> {
    // Arrange
    // (no resources)

    // Act
    let result = app.command("resources:view").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No resources found.");

    Ok(())
}

#[laravel::test]
async fn viewing_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();

    // Act
    let result = app.command(&format!("resources:view {missing_id}")).await;

    // Assert
    result.assert_failed();

    Ok(())
}
