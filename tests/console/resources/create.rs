use app::events::ResourceCreated;
use app::models::Resource;
use laravel::event;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_resource_via_prompts_persists_it_and_dispatches_an_event(app: Application) -> laravel::Result<()> {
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

    assert!(resource.enabled);
    assert_eq!(resource.description.as_deref(), Some("Blog posts"));
    assert!(!resource.read_only);
    assert!(!resource.allow_anonymous_access);

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);
    events.assert_dispatched_times::<ResourceCreated>(1);

    Ok(())
}

#[laravel::test]
async fn creating_a_resource_with_cli_arguments_skips_field_prompts(app: Application) -> laravel::Result<()> {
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

    assert!(!resource.enabled);
    assert_eq!(resource.description.as_deref(), Some("Static pages"));
    assert!(resource.read_only);
    assert!(resource.allow_anonymous_access);

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn creating_with_a_cli_name_still_prompts_for_remaining_fields(app: Application) -> laravel::Result<()> {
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

    assert!(!resource.enabled);
    assert_eq!(resource.description.as_deref(), Some("Long-form articles"));
    assert!(resource.read_only);
    assert!(!resource.allow_anonymous_access);

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn declining_creation_leaves_the_database_unchanged(app: Application) -> laravel::Result<()> {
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
async fn creating_rejects_a_duplicate_cli_name(app: Application) -> laravel::Result<()> {
    Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let events = event::fake();

    let result = app.command("resources:create posts true Again false false").await;

    result
        .assert_failed()
        .assert_error_output_contains("a resource named `posts` already exists");

    app.assert_database_count("_resources", 1).await;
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
        .assert_error_output_contains("Name can only contain letters, digits, and underscores");

    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_a_dashed_cli_name(app: Application) -> laravel::Result<()> {
    let events = event::fake();

    let result = app.command("resources:create blog-posts").await;

    result
        .assert_failed()
        .assert_error_output_contains("Name can only contain letters, digits, and underscores");

    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_a_system_prefixed_cli_name(app: Application) -> laravel::Result<()> {
    let events = event::fake();

    let result = app.command("resources:create _internal").await;

    result
        .assert_failed()
        .assert_error_output_contains("Names starting with `_` are reserved for system tables");

    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_the_reserved_auth_users_name(app: Application) -> laravel::Result<()> {
    let events = event::fake();

    let result = app.command("resources:create auth_users").await;

    result
        .assert_failed()
        .assert_error_output_contains("`auth_users` is a reserved resource name");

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
