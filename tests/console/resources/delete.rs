use app::events::ResourceDeleted;
use app::models::Resource;
use laravel::event;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn deleting_a_resource_by_id_removes_it_and_dispatches_an_event(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("resources:delete {}", resource.id))
        .expects_confirmation(
            format!("Delete resource {} - {}?", resource.name, resource.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Resource deleted successfully.");

    // Assert
    app.assert_database_missing(
        "_resources",
        json!({
            "id": resource.id,
        }),
    )
    .await;

    events.assert_dispatched_where::<ResourceDeleted>(|event| event.resource.id == resource.id);
    events.assert_dispatched_times::<ResourceDeleted>(1);

    Ok(())
}

#[laravel::test]
async fn deleting_a_resource_via_prompt_removes_it_and_dispatches_an_event(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);
    let events = event::fake();

    // Act
    app.command("resources:delete")
        .expects_question("Which resource would you like to delete?", &label)
        .expects_confirmation(
            format!("Delete resource {} - {}?", resource.name, resource.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Resource deleted successfully.");

    // Assert
    app.assert_database_missing(
        "_resources",
        json!({
            "id": resource.id,
        }),
    )
    .await;

    events.assert_dispatched_where::<ResourceDeleted>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn declining_deletion_leaves_the_resource_unchanged(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("resources:delete {}", resource.id))
        .expects_confirmation(
            format!("Delete resource {} - {}?", resource.name, resource.id),
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains("Deletion cancelled.");

    // Assert
    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
        }),
    )
    .await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn deleting_with_no_resources_reports_an_error(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("resources:delete").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No resources found.");

    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn deleting_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();
    let events = event::fake();

    // Act
    let result = app.command(&format!("resources:delete {missing_id}")).await;

    // Assert
    result.assert_failed();
    events.assert_nothing_dispatched();

    Ok(())
}
