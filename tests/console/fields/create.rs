use app::events::FieldCreated;
use app::models::{Field, Resource};
use laravel::event;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_field_via_prompts_persists_it_and_dispatches_an_event(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("fields:create")
        .expects_question("Name of the field", "title")
        .expects_choice("Content type (optional)", Some("string"))
        .expects_question("Display name", "Title")
        .expects_question("Description of the field", "The post title")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field title created successfully");

    // Assert
    let field = Field::query().filter(Field::name.eq("title")).first_or_fail().await?;

    assert_eq!(field.field_type, "string");
    assert_eq!(field.content_type.as_deref(), Some("string"));
    assert_eq!(field.display_name.as_deref(), Some("Title"));
    assert_eq!(field.description.as_deref(), Some("The post title"));

    events.assert_dispatched_where::<FieldCreated>(|event| event.field.id == field.id);
    events.assert_dispatched_times::<FieldCreated>(1);

    Ok(())
}

#[laravel::test]
async fn creating_a_field_with_cli_arguments_skips_field_prompts(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("fields:create slug string Slug 'URL slug'")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field slug created successfully");

    // Assert
    let field = Field::query().filter(Field::name.eq("slug")).first_or_fail().await?;

    assert_eq!(field.field_type, "string");
    assert_eq!(field.content_type.as_deref(), Some("string"));
    assert_eq!(field.display_name.as_deref(), Some("Slug"));
    assert_eq!(field.description.as_deref(), Some("URL slug"));

    events.assert_dispatched_where::<FieldCreated>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn creating_with_a_cli_name_still_prompts_for_remaining_fields(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("fields:create body")
        .expects_choice("Content type (optional)", Some("text"))
        .expects_question("Display name", "Body")
        .expects_question("Description of the field", "Main content")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field body created successfully");

    // Assert
    let field = Field::query().filter(Field::name.eq("body")).first_or_fail().await?;

    assert_eq!(field.field_type, "text");
    assert_eq!(field.content_type.as_deref(), Some("text"));
    assert_eq!(field.display_name.as_deref(), Some("Body"));
    assert_eq!(field.description.as_deref(), Some("Main content"));

    events.assert_dispatched_where::<FieldCreated>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn creating_a_field_can_assign_it_to_a_resource(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);

    // Act
    app.command("fields:create title string Title ''")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be created?", true)
        .expects_confirmation("Assign this field to a resource?", true)
        .expects_question("Which resource should this field be assigned to?", &label)
        .expects_confirmation("Required on create?", false)
        .expects_confirmation("Sortable?", false)
        .expects_confirmation("Searchable?", false)
        .expects_confirmation("Unique?", false)
        .expects_multiselect("Validation rules (optional)", Vec::<&str>::new())
        .expects_question("Default value (optional)", "")
        .await
        .assert_successful()
        .assert_error_output_contains("Field title created successfully")
        .assert_error_output_contains("Field assigned to resource successfully");

    // Assert
    let field = Field::query()
        .filter(Field::name.eq("title"))
        .with(Field::resources)
        .first_or_fail()
        .await?;

    let assigned = field
        .resources
        .iter()
        .find(|assigned| assigned.id == resource.id)
        .expect("field should be assigned to resource");
    assert!(!assigned.join.required);
    assert!(!assigned.join.sortable);
    assert!(!assigned.join.searchable);
    assert!(!assigned.join.unique);
    events.assert_dispatched_where::<FieldCreated>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn declining_creation_leaves_the_database_unchanged(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("fields:create draft string Draft ''")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be created?", false)
        .await
        .assert_successful();

    // Assert
    app.assert_database_count("_fields", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_an_invalid_cli_name(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("fields:create 'bad name!'").await;

    // Assert
    result
        .assert_failed()
        .assert_error_output_contains("Name can only contain letters, digits, and underscores");

    app.assert_database_count("_fields", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_a_duplicate_cli_name(app: Application) -> laravel::Result<()> {
    Field::factory().state(|field, _| field.name("title")).create().await?;
    let events = event::fake();

    let result = app.command("fields:create title string Title ''").await;

    result
        .assert_failed()
        .assert_error_output_contains("a field named `title` already exists");

    app.assert_database_count("_fields", 1).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_a_system_prefixed_cli_name(app: Application) -> laravel::Result<()> {
    let events = event::fake();

    let result = app.command("fields:create _internal").await;

    result
        .assert_failed()
        .assert_error_output_contains("Names starting with `_` are reserved for system tables");

    app.assert_database_count("_fields", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_an_empty_cli_name(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("fields:create ''").await;

    // Assert
    result
        .assert_failed()
        .assert_error_output_contains("Name cannot be empty");

    app.assert_database_count("_fields", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_rejects_an_invalid_cli_content_type(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("fields:create title bogus").await;

    // Assert
    result
        .assert_failed()
        .assert_error_output_contains("invalid content type `bogus`");

    app.assert_database_count("_fields", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_a_sensitive_field_persists_the_flag(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    app.command("fields:create api_key string 'API key' 'A secret'")
        .expects_confirmation("Should the field be sensitive?", true)
        .expects_confirmation("Should the field be created?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field api_key created successfully");

    // Assert
    let field = Field::query().filter(Field::name.eq("api_key")).first_or_fail().await?;

    assert!(field.sensitive);
    events.assert_dispatched_where::<FieldCreated>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn creating_a_relation_field_skips_the_sensitive_prompt(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);

    // Act
    app.command("fields:create owner relation Owner ''")
        .expects_question("Target resource", &label)
        .expects_choice("Relation type", "many-to-one")
        .expects_question("Include alias (optional)", "")
        .expects_choice("onDelete", "cascade")
        .expects_confirmation("Should the field be created?", true)
        .expects_confirmation("Assign this field to a resource?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("Field owner created successfully");

    // Assert
    let field = Field::query().filter(Field::name.eq("owner")).first_or_fail().await?;

    assert_eq!(field.field_type, "relation");
    assert!(!field.sensitive);

    Ok(())
}

#[laravel::test]
async fn creating_a_sensitive_field_assigns_without_unique_search_or_sort(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);

    // Act
    app.command("fields:create api_key string 'API key' ''")
        .expects_confirmation("Should the field be sensitive?", true)
        .expects_confirmation("Should the field be created?", true)
        .expects_confirmation("Assign this field to a resource?", true)
        .expects_question("Which resource should this field be assigned to?", &label)
        .expects_confirmation("Required on create?", false)
        .expects_multiselect("Validation rules (optional)", Vec::<&str>::new())
        .expects_question("Default value (optional)", "")
        .await
        .assert_successful()
        .assert_error_output_contains("Field api_key created successfully")
        .assert_error_output_contains("Field assigned to resource successfully");

    // Assert
    let field = Field::query()
        .filter(Field::name.eq("api_key"))
        .with(Field::resources)
        .first_or_fail()
        .await?;
    let assigned = field
        .resources
        .iter()
        .find(|assigned| assigned.id == resource.id)
        .expect("field should be assigned to resource");

    assert!(field.sensitive);
    assert!(!assigned.join.sortable);
    assert!(!assigned.join.searchable);
    assert!(!assigned.join.unique);

    Ok(())
}

#[laravel::test]
async fn a_relation_can_target_auth_users_without_any_resources(app: Application) -> laravel::Result<()> {
    // Act
    app.command("fields:create owner_id relation Owner ''")
        .expects_question("Target resource", "auth_users")
        .expects_choice("Relation type", "many-to-one")
        .expects_question("Include alias (optional)", "owner")
        .expects_choice("onDelete", "restrict")
        .expects_confirmation("Should the field be created?", true)
        .await
        .assert_successful();

    // Assert
    let field = Field::find_live_by_name_or_fail("owner_id").await?;
    assert_eq!(
        field.relations,
        Some(json!({ "resource": "auth_users", "type": "many-to-one", "name": "owner", "onDelete": "restrict" }))
    );

    Ok(())
}
