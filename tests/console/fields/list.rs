use app::models::Field;
use laravel::testing::prelude::*;

#[laravel::test]
async fn listing_fields_prints_their_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let title = Field::factory()
        .state(|field, _| {
            field
                .name("title")
                .display_name("Title")
                .description("The title")
                .content_type("string")
        })
        .create()
        .await?;
    let body = Field::factory()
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
    let result = app.command("fields:list").await;

    // Assert
    result
        .assert_successful()
        .assert_output_contains(&title.name)
        .assert_output_contains("The title")
        .assert_output_contains(&title.id.to_string())
        .assert_output_contains(&body.name)
        .assert_output_contains("Main content")
        .assert_output_contains(&body.id.to_string());

    Ok(())
}

#[laravel::test]
async fn listing_fields_with_none_offers_to_create_one(app: Application) -> laravel::Result<()> {
    app.command("fields:list")
        .expects_confirmation("Create a new field?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No fields found.");

    Ok(())
}
