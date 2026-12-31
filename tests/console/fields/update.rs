use app::events::FieldUpdated;
use app::models::{Field, Resource};
use laravel::event;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn updating_a_field_by_id_persists_changes_and_dispatches_an_event(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("title")
                .display_name("Title")
                .description("Old description")
                .content_type("string")
        })
        .create()
        .await?;
    let events = event::fake();

    // Act
    app.command(&format!("fields:update {}", field.id))
        .expects_question("Name of the field", "headline")
        .expects_choice("Content type (optional)", Some("text"))
        .expects_question("Display name", "Headline")
        .expects_question("Description of the field", "New description")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be updated?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field updated successfully.");

    // Assert
    let field = Field::find_or_fail(field.id).await?;

    assert_eq!(field.name, "headline");
    assert_eq!(field.field_type, "text");
    assert_eq!(field.content_type.as_deref(), Some("text"));
    assert_eq!(field.display_name.as_deref(), Some("Headline"));
    assert_eq!(field.description.as_deref(), Some("New description"));

    events
        .assert_dispatched_where::<FieldUpdated>(|event| event.field.id == field.id && event.field.name == "headline");
    events.assert_dispatched_times::<FieldUpdated>(1);

    Ok(())
}

#[laravel::test]
async fn updating_a_field_via_prompt_persists_changes(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| field.name("title").display_name("Title").content_type("string"))
        .create()
        .await?;
    let events = event::fake();

    // Act
    app.command("fields:update")
        .expects_search("Which field would you like to update?", "title", field.id)
        .expects_question("Name of the field", "title")
        .expects_choice("Content type (optional)", Some("string"))
        .expects_question("Display name", "Post Title")
        .expects_question("Description of the field", "Updated")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be updated?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field updated successfully.");

    // Assert
    let field = Field::find_or_fail(field.id).await?;

    assert_eq!(field.display_name.as_deref(), Some("Post Title"));
    assert_eq!(field.description.as_deref(), Some("Updated"));
    events.assert_dispatched_where::<FieldUpdated>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn declining_update_leaves_the_field_unchanged(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("title")
                .display_name("Title")
                .description("Keep me")
                .content_type("string")
        })
        .create()
        .await?;
    let events = event::fake();

    // Act
    app.command(&format!("fields:update {}", field.id))
        .expects_question("Name of the field", "changed")
        .expects_choice("Content type (optional)", Some("text"))
        .expects_question("Display name", "Changed")
        .expects_question("Description of the field", "Changed")
        .expects_confirmation("Should the field be sensitive?", false)
        .expects_confirmation("Should the field be updated?", false)
        .await
        .assert_successful()
        .assert_output_contains("Update cancelled.");

    // Assert
    let field = Field::find_or_fail(field.id).await?;

    assert_eq!(field.name, "title");
    assert_eq!(field.display_name.as_deref(), Some("Title"));
    assert_eq!(field.description.as_deref(), Some("Keep me"));
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn updating_with_no_fields_reports_an_error(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();

    // Act
    let result = app.command("fields:update").await;

    // Assert
    result
        .assert_successful()
        .assert_error_output_contains("No fields found.");
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn updating_an_unknown_id_fails(app: Application) -> laravel::Result<()> {
    // Arrange
    let missing_id = Uuid::nil();
    let events = event::fake();

    // Act
    let result = app.command(&format!("fields:update {missing_id}")).await;

    // Assert
    result.assert_failed();
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn updating_a_field_can_mark_it_sensitive(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| field.name("api_key").display_name("API key").content_type("string"))
        .create()
        .await?;

    // Act
    app.command(&format!("fields:update {}", field.id))
        .expects_question("Name of the field", "api_key")
        .expects_choice("Content type (optional)", Some("string"))
        .expects_question("Display name", "API key")
        .expects_question("Description of the field", "")
        .expects_confirmation("Should the field be sensitive?", true)
        .expects_confirmation("Should the field be updated?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field updated successfully.");

    // Assert
    let field = Field::find_or_fail(field.id).await?;
    assert!(field.sensitive);

    Ok(())
}

#[laravel::test]
async fn updating_a_relation_field_skips_the_sensitive_prompt(app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("owner")
                .field_type("relation")
                .content_type("relation")
                .relations(Some(json!({
                    "resource": "posts",
                    "type": "many-to-one",
                    "onDelete": "cascade"
                })))
        })
        .create()
        .await?;
    let label = format!("{} - {}", resource.name, resource.id);

    // Act
    app.command(&format!("fields:update {}", field.id))
        .expects_question("Name of the field", "owner")
        .expects_choice("Content type (optional)", Some("relation"))
        .expects_question("Display name", "owner")
        .expects_question("Description of the field", "")
        .expects_question("Target resource", &label)
        .expects_choice("Relation type", "many-to-one")
        .expects_question("Include alias (optional)", "")
        .expects_choice("onDelete", "cascade")
        .expects_confirmation("Should the field be updated?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Field updated successfully.");

    // Assert
    let field = Field::find_or_fail(field.id).await?;
    assert!(!field.sensitive);

    Ok(())
}

#[laravel::test]
async fn updating_a_legacy_relation_stores_the_current_shape(app: Application) -> laravel::Result<()> {
    // Arrange
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("owner")
                .field_type("relation")
                .content_type("relation")
                .relations(Some(json!({ "target": "auth_users", "cardinality": "to-one" })))
        })
        .create()
        .await?;

    // Act
    app.command(&format!("fields:update {}", field.id))
        .expects_question("Name of the field", "owner")
        .expects_choice("Content type (optional)", Some("relation"))
        .expects_question("Display name", "Owner")
        .expects_question("Description of the field", "Who owns it")
        .expects_question("Target resource", "auth_users")
        .expects_choice("Relation type", "many-to-one")
        .expects_question("Include alias (optional)", "")
        .expects_choice("onDelete", "cascade")
        .expects_confirmation("Should the field be updated?", true)
        .await
        .assert_successful();

    // Assert
    let field = Field::find_or_fail(field.id).await?;
    assert_eq!(field.description.as_deref(), Some("Who owns it"));
    assert_eq!(
        field.relations,
        Some(json!({ "resource": "auth_users", "type": "many-to-one", "onDelete": "cascade" }))
    );

    Ok(())
}
