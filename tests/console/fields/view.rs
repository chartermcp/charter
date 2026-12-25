use app::models::{Field, Resource};
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn viewing_a_field_by_id_prints_its_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("title")
                .display_name("Title")
                .description("The title")
                .content_type("string")
        })
        .create()
        .await?;

    // Act
    let result = app.command(&format!("fields:view {}", field.id)).await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&field.name)
        .assert_output_contains("Title")
        .assert_output_contains("The title")
        .assert_output_contains(&field.id.to_string());

    Ok(())
}

#[laravel::test]
async fn viewing_a_field_via_prompt_prints_its_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("body")
                .field_type("text")
                .display_name("Body")
                .description("Main content")
                .content_type("text")
        })
        .create()
        .await?;

    // Act
    let result = app
        .command("fields:view")
        .expects_search("Which field would you like to view?", "body", field.id)
        .await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&field.name)
        .assert_output_contains("Body")
        .assert_output_contains("Main content")
        .assert_output_contains(&field.id.to_string());

    Ok(())
}

#[laravel::test]
async fn viewing_a_field_includes_assigned_resources(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| field.name("title").display_name("Title"))
        .create()
        .await?;
    field.resources().attach(resource.id).await?;

    // Act
    let result = app.command(&format!("fields:view {}", field.id)).await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&field.name)
        .assert_output_contains(&resource.name)
        .assert_output_contains(&resource.id.to_string())
        .assert_error_output_contains("Assigned resources");

    Ok(())
}

#[laravel::test]
async fn viewing_with_no_fields_reports_an_error(app: Application) -> laravel::Result<()> {
    // Arrange
    // (no fields)

    // Act
    let result = app.command("fields:view").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No fields found.");

    Ok(())
}

#[laravel::test]
async fn viewing_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();

    // Act
    let result = app.command(&format!("fields:view {missing_id}")).await;

    // Assert
    result.assert_failed();

    Ok(())
}

#[laravel::test]
async fn viewing_a_sensitive_field_prints_the_flag(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| field.name("api_key").display_name("API key").sensitive(true))
        .create()
        .await?;

    // Act
    let result = app.command(&format!("fields:view {}", field.id)).await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains("Sensitive")
        .assert_output_contains("Yes")
        .assert_output_contains(&field.name);

    Ok(())
}
