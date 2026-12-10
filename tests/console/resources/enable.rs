use app::events::ResourceEnabled;
use app::models::Resource;
use laravel::event;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn enabling_a_resource_by_id_marks_it_enabled(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().disabled().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("resources:enable {}", resource.id))
        .expects_confirmation(
            format!("Enable resource {} - {}?", resource.name, resource.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Resource enabled successfully.");

    // Assert
    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
            "enabled": true,
        }),
    )
    .await;

    events.assert_dispatched_where::<ResourceEnabled>(|event| {
        event.resource.id == resource.id && event.resource.enabled
    });
    events.assert_dispatched_times::<ResourceEnabled>(1);

    Ok(())
}

#[laravel::test]
async fn enabling_a_resource_via_prompt_marks_it_enabled(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .disabled()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);
    let events = event::fake();

    // Act
    app.command("resources:enable")
        .expects_question("Which resource would you like to enable?", &label)
        .expects_confirmation(
            format!("Enable resource {} - {}?", resource.name, resource.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Resource enabled successfully.");

    // Assert
    app.assert_database_has(
        "_resources",
        json!({
            "id": resource.id,
            "enabled": true,
        }),
    )
    .await;

    events.assert_dispatched_where::<ResourceEnabled>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn declining_enable_leaves_the_resource_disabled(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().disabled().create().await?;
    let events = event::fake();

    // Act
    app.command(&format!("resources:enable {}", resource.id))
        .expects_confirmation(
            format!("Enable resource {} - {}?", resource.name, resource.id),
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains("Enable cancelled.");

    // Assert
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
async fn enabling_an_already_enabled_resource_is_a_no_op(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory().enabled().create().await?;
    let events = event::fake();

    // Act
    let result = app.command(&format!("resources:enable {}", resource.id)).await;

    // Assert
    result.assert_successful().assert_output_contains(&format!(
        "Resource {} - {} is already enabled.",
        resource.name, resource.id
    ));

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
async fn enabling_with_no_disabled_resources_reports_an_error(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    Resource::factory().enabled().create().await?;
    let events = event::fake();

    // Act
    let result = app.command("resources:enable").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No disabled resources found.");
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn enabling_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();
    let events = event::fake();

    // Act
    let result = app.command(&format!("resources:enable {missing_id}")).await;

    // Assert
    result.assert_failed();
    events.assert_nothing_dispatched();

    Ok(())
}
