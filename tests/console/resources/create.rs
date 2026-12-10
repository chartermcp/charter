use app::events::ResourceCreated;
use app::models::Resource;
use laravel::event;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_resource_persists_it_and_dispatches_an_event(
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

    events.assert_dispatched_where::<ResourceCreated>(|event| event.id == resource.id);
    events.assert_dispatched_times::<ResourceCreated>(1);

    Ok(())
}

#[laravel::test]
async fn declining_creation_leaves_the_database_unchanged(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("resources:create")
        .expects_question("Name of the resource", "pages")
        .expects_confirmation("Should the resource be enabled?", true)
        .expects_question("Description of the resource", "")
        .expects_confirmation("Should the resource be read-only?", false)
        .expects_confirmation("Should the resource allow anonymous access?", false)
        .expects_confirmation("Should the resource be created?", false)
        .await
        .assert_successful();

    // Assert
    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}
