use app::events::ResourceDisabled;
use app::models::Resource;
use laravel::event;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn disabling_a_resource_by_id_marks_it_disabled(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().enabled().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("resources:disable {}", resource.id))
        .expects_confirmation(
            format!("Disable resource {} - {}?", resource.name, resource.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Resource disabled successfully.");

    // Assert
    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
            "enabled": false,
        }),
    )
    .await;

    events.assert_dispatched_where::<ResourceDisabled>(|event| {
        event.resource.id == resource.id && !event.resource.enabled
    });
    events.assert_dispatched_times::<ResourceDisabled>(1);

    Ok(())
}

#[laravel::test]
async fn disabling_a_resource_via_prompt_marks_it_disabled(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .enabled()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);
    let events = event::fake();

    // Act
    app.command("resources:disable")
        .expects_question("Which resource would you like to disable?", &label)
        .expects_confirmation(
            format!("Disable resource {} - {}?", resource.name, resource.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Resource disabled successfully.");

    // Assert
    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
            "enabled": false,
        }),
    )
    .await;

    events.assert_dispatched_where::<ResourceDisabled>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn declining_disable_leaves_the_resource_enabled(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().enabled().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("resources:disable {}", resource.id))
        .expects_confirmation(
            format!("Disable resource {} - {}?", resource.name, resource.id),
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains("Disable cancelled.");

    // Assert
    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
            "enabled": true,
        }),
    )
    .await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn disabling_an_already_disabled_resource_is_a_no_op(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().disabled().create().await?;
    let events = event::fake();

    // Act
    let result = app
        .command(&format!("resources:disable {}", resource.id))
        .await;

    // Assert
    result.assert_successful().assert_output_contains(&format!(
        "Resource {} - {} is already disabled.",
        resource.name, resource.id
    ));

    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
            "enabled": false,
        }),
    )
    .await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn disabling_with_no_enabled_resources_reports_an_error(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    Resource::factory().disabled().create().await?;
    let events = event::fake();

    // Act
    let result = app.command("resources:disable").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No enabled resources found.");
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn disabling_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();
    let events = event::fake();

    // Act
    let result = app.command(&format!("resources:disable {missing_id}")).await;

    // Assert
    result.assert_failed();
    events.assert_nothing_dispatched();

    Ok(())
}
