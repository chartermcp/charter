use app::events::ResourceCreated;
use app::models::Resource;
use laravel::event;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_resource_via_prompts_persists_it_and_dispatches_an_event(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("resources:create")
        .expects_question("Name of the resource", "posts")
        .expects_confirmation("Should the resource be enabled?", true)
        .expects_question("Description of the resource", "Blog posts")
        .expects_confirmation("Should the resource be read-only?", false)
        .expects_confirmation("Should the resource allow anonymous access?", false)
        .expects_confirmation("Should the resource be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Resource posts created successfully");

    // Assert
    let resource = Resource::query()
        .filter(Resource::name.eq("posts"))
        .first_or_fail()
        .await?;

    assert_eq!(resource.enabled, true);
    assert_eq!(resource.description.as_deref(), Some("Blog posts"));
    assert_eq!(resource.read_only, false);
    assert_eq!(resource.allow_anonymous_access, false);

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);
    events.assert_dispatched_times::<ResourceCreated>(1);

    Ok(())
}

#[laravel::test]
async fn creating_a_resource_with_cli_arguments_skips_field_prompts(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("resources:create pages false 'Static pages' true true")
        .expects_confirmation("Should the resource be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Resource pages created successfully");

    // Assert
    let resource = Resource::query()
        .filter(Resource::name.eq("pages"))
        .first_or_fail()
        .await?;

    assert_eq!(resource.enabled, false);
    assert_eq!(resource.description.as_deref(), Some("Static pages"));
    assert_eq!(resource.read_only, true);
    assert_eq!(resource.allow_anonymous_access, true);

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn creating_with_a_cli_name_still_prompts_for_remaining_fields(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("resources:create articles")
        .expects_confirmation("Should the resource be enabled?", false)
        .expects_question("Description of the resource", "Long-form articles")
        .expects_confirmation("Should the resource be read-only?", true)
        .expects_confirmation("Should the resource allow anonymous access?", false)
        .expects_confirmation("Should the resource be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Resource articles created successfully");

    // Assert
    let resource = Resource::query()
        .filter(Resource::name.eq("articles"))
        .first_or_fail()
        .await?;

    assert_eq!(resource.enabled, false);
    assert_eq!(resource.description.as_deref(), Some("Long-form articles"));
    assert_eq!(resource.read_only, true);
    assert_eq!(resource.allow_anonymous_access, false);

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn declining_creation_leaves_the_database_unchanged(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("resources:create drafts true '' false false")
        .expects_confirmation("Should the resource be created?", false)
        .await
        .assert_successful();

    // Assert
    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_an_invalid_cli_name(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("resources:create 'bad name!'").await;

    // Assert
    result
        .assert_failed()
        .assert_error_output_contains(
            "Name can only contain alphanumeric characters and dashes",
        );

    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_an_empty_cli_name(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("resources:create ''").await;

    // Assert
    result
        .assert_failed()
        .assert_error_output_contains("Name cannot be empty");

    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}
