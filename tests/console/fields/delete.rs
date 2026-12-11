use app::events::FieldDeleted;
use app::models::Field;
use laravel::event;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn deleting_a_field_by_id_removes_it_and_dispatches_an_event(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("fields:delete {}", field.id))
        .expects_confirmation(
            format!("Delete field {} - {}?", field.name, field.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Field deleted successfully.");

    // Assert
    app.assert_database_missing(
        "_fields",
        json!({
            "id": field.id,
        }),
    )
    .await;

    events.assert_dispatched_where::<FieldDeleted>(|event| event.field.id == field.id);
    events.assert_dispatched_times::<FieldDeleted>(1);

    Ok(())
}

#[laravel::test]
async fn deleting_a_field_via_prompt_removes_it_and_dispatches_an_event(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| field.name("title"))
        .create()
        .await?;
    let label = format!("{} - {}", field.name, field.id);
    let events = event::fake();

    // Act
    app.command("fields:delete")
        .expects_question("Which field would you like to delete?", &label)
        .expects_confirmation(
            format!("Delete field {} - {}?", field.name, field.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Field deleted successfully.");

    // Assert
    app.assert_database_missing(
        "_fields",
        json!({
            "id": field.id,
        }),
    )
    .await;

    events.assert_dispatched_where::<FieldDeleted>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn declining_deletion_leaves_the_field_unchanged(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("fields:delete {}", field.id))
        .expects_confirmation(
            format!("Delete field {} - {}?", field.name, field.id),
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains("Deletion cancelled.");

    // Assert
    app.assert_database_has(
        "_fields",
        json!({
            "id": field.id,
        }),
    )
    .await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn deleting_with_no_fields_reports_an_error(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("fields:delete").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No fields found.");
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn deleting_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();
    let events = event::fake();

    // Act
    let result = app.command(&format!("fields:delete {missing_id}")).await;

    // Assert
    result.assert_failed();
    events.assert_nothing_dispatched();

    Ok(())
}
