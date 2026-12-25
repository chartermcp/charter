use app::events::{FieldCreated, FieldDeleted};
use app::models::{Field, Resource};
use laravel::event;
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

async fn posts() -> laravel::Result<Resource> {
    Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await
}

#[laravel::test]
async fn creating_a_field_defaults_to_a_string(_app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();
    let client = connect().await;

    // Act
    client
        .call("fields_create", json!({ "name": "title", "display_name": "Title" }))
        .await
        .assert_ok();

    // Assert
    let field = Field::find_live_by_name_or_fail("title").await?;
    assert_eq!(field.field_type, "string");
    assert_eq!(field.display_name.as_deref(), Some("Title"));
    events.assert_dispatched_where::<FieldCreated>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn creating_a_field_validates_its_name_type_and_extras(_app: Application) -> laravel::Result<()> {
    // Arrange
    Field::factory().state(|field, _| field.name("title")).create().await?;
    let before = Field::all_live().await?.len();
    let client = connect().await;

    // Act
    client
        .call("fields_create", json!({ "name": "title" }))
        .await
        .assert_error_contains("a field named `title` already exists");
    client
        .call("fields_create", json!({ "name": "other", "content_type": "colour" }))
        .await
        .assert_error_contains("invalid content type `colour`");
    client
        .call("fields_create", json!({ "name": "status", "content_type": "enum" }))
        .await
        .assert_error_contains("enum fields require `enumValues`");
    client
        .call("fields_create", json!({ "name": "note", "enum_values": ["a"] }))
        .await
        .assert_error_contains("`enumValues` is only valid for enum fields");
    client
        .call(
            "fields_create",
            json!({ "name": "owner", "content_type": "relation", "relation": { "resource": "ghosts", "type": "many-to-one" } }),
        )
        .await
        .assert_error_contains("relation targets unknown resource `ghosts`");

    // Assert
    assert_eq!(Field::all_live().await?.len(), before);

    Ok(())
}

#[laravel::test]
async fn creating_a_field_can_attach_it_to_a_resource(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = posts().await?;
    let client = connect().await;

    // Act
    let reply = client
        .call(
            "fields_create",
            json!({
                "name": "title",
                "resource": "posts",
                "binding": { "required": true, "searchable": true },
            }),
        )
        .await;
    let created = reply.assert_ok();

    // Assert
    assert_eq!(created["field"]["name"], "title");
    assert_eq!(created["resource"]["name"], "posts");

    let field = Field::find_live_by_name_or_fail("title").await?;
    let bound = resource.fields().joined().find_or_fail(field.id).await?;
    assert!(bound.join.required);
    assert!(bound.join.searchable);

    Ok(())
}

#[laravel::test]
async fn a_binding_without_a_resource_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    posts().await?;
    let client = connect().await;

    // Act
    client
        .call(
            "fields_create",
            json!({ "name": "title", "binding": { "required": true } }),
        )
        .await
        .assert_error_contains("binding is only valid together with resource");
    client
        .call(
            "fields_create",
            json!({
                "name": "views",
                "content_type": "number",
                "resource": "posts",
                "binding": { "validations": { "min_length": 1 } },
            }),
        )
        .await
        .assert_error_contains("min_length");

    // Assert
    app.assert_database_count("_fields", 0).await;

    Ok(())
}

#[laravel::test]
async fn creating_enum_and_relation_fields_stores_their_settings(_app: Application) -> laravel::Result<()> {
    // Arrange
    posts().await?;
    let client = connect().await;

    // Act
    client
        .call(
            "fields_create",
            json!({ "name": "status", "content_type": "enum", "enum_values": ["draft", "published"] }),
        )
        .await
        .assert_ok();
    client
        .call(
            "fields_create",
            json!({
                "name": "parent",
                "content_type": "relation",
                "relation": { "resource": "posts", "type": "many-to-one", "onDelete": "restrict" },
            }),
        )
        .await
        .assert_ok();

    // Assert
    let status = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(status.enum_values, Some(json!(["draft", "published"])));

    let parent = Field::find_live_by_name_or_fail("parent").await?;
    assert_eq!(
        parent.relations,
        Some(json!({ "resource": "posts", "type": "many-to-one", "onDelete": "restrict" }))
    );

    Ok(())
}

#[laravel::test]
async fn updating_a_field_keeps_what_is_not_given(_app: Application) -> laravel::Result<()> {
    // Act
    let client = connect().await;
    client
        .call(
            "fields_create",
            json!({ "name": "status", "content_type": "enum", "enum_values": ["draft"], "description": "State" }),
        )
        .await
        .assert_ok();

    client
        .call(
            "fields_update",
            json!({ "field": "status", "enum_values": ["draft", "live"] }),
        )
        .await
        .assert_ok();

    // Assert
    let field = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(field.enum_values, Some(json!(["draft", "live"])));
    assert_eq!(field.description.as_deref(), Some("State"));
    assert_eq!(field.field_type, "enum");

    // Act
    client
        .call("fields_update", json!({ "field": "status", "content_type": "string" }))
        .await
        .assert_ok();

    // Assert
    let field = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(field.field_type, "string");
    assert_eq!(field.enum_values, None);

    Ok(())
}

#[laravel::test]
async fn attaching_a_field_stores_its_rules_and_detaching_removes_them(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = posts().await?;
    let field = Field::factory()
        .state(|field, _| field.name("title").field_type("string").content_type("string"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call(
            "fields_attach",
            json!({
                "field": "title",
                "resource": "posts",
                "required": true,
                "sortable": true,
                "validations": { "min_length": 1, "max_length": 255 },
                "default_value": "Untitled",
            }),
        )
        .await
        .assert_ok();

    // Assert
    let bound = resource.fields().joined().find_or_fail(field.id).await?;
    assert!(bound.join.required);
    assert!(bound.join.sortable);
    assert!(!bound.join.unique);
    assert_eq!(
        bound.join.validations,
        Some(json!({ "min_length": 1, "max_length": 255 }))
    );
    assert_eq!(bound.join.default_value, Some(json!("Untitled")));

    // Act
    client
        .call("fields_attach", json!({ "field": "title", "resource": "posts" }))
        .await
        .assert_error_contains("is already attached");

    client
        .call(
            "fields_update_binding",
            json!({ "field": "title", "resource": "posts", "unique": true }),
        )
        .await
        .assert_ok();

    // Assert
    let bound = resource.fields().joined().find_or_fail(field.id).await?;
    assert!(bound.join.unique);
    assert!(!bound.join.required);
    assert_eq!(bound.join.validations, None);

    // Act
    let view = client.call("fields_view", json!({ "field": "title" })).await;
    assert_eq!(view.assert_ok()["resources"][0]["name"], "posts");
    assert!(
        view.value["allowed_validation_rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rule| rule["rule"] == "min_length")
    );

    client
        .call("fields_detach", json!({ "field": "title", "resource": "posts" }))
        .await
        .assert_ok();
    assert!(resource.fields().joined().find(field.id).await?.is_none());

    client
        .call("fields_detach", json!({ "field": "title", "resource": "posts" }))
        .await
        .assert_error_contains("is not attached");

    Ok(())
}

#[laravel::test]
async fn attaching_refuses_rules_that_do_not_fit_the_field(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = posts().await?;
    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string").content_type("string"))
        .create()
        .await?;
    Field::factory()
        .state(|field, _| {
            field
                .name("status")
                .field_type("enum")
                .content_type("enum")
                .enum_values(Some(json!(["draft", "live"])))
        })
        .create()
        .await?;
    let client = connect().await;

    for (field, arguments, reason) in [
        ("title", json!({ "validations": { "min_value": 1 } }), "validations"),
        ("title", json!({ "default_value": 5 }), "defaultValue"),
        (
            "title",
            json!({ "generated_from": { "transform": "slug", "field": "title" } }),
            "generatedFrom",
        ),
        (
            "status",
            json!({ "validations": { "one_of": ["other"] } }),
            "not in `enumValues`",
        ),
    ] {
        let mut arguments = arguments;
        arguments["field"] = json!(field);
        arguments["resource"] = json!("posts");

        // Act
        client
            .call("fields_attach", arguments)
            .await
            .assert_error_contains(reason);
    }

    // Assert
    assert!(resource.fields().joined().find(title.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn deleting_a_field_detaches_it_and_dispatches_an_event(_app: Application) -> laravel::Result<()> {
    // Act
    let resource = posts().await?;
    let field = Field::factory().state(|field, _| field.name("title")).create().await?;
    let client = connect().await;
    client
        .call("fields_attach", json!({ "field": "title", "resource": "posts" }))
        .await
        .assert_ok();
    let events = event::fake();

    client
        .call("fields_delete", json!({ "field": "title" }))
        .await
        .assert_ok();

    // Assert
    assert!(Field::find_live_or_fail(field.id).await.is_err());
    assert!(resource.fields().joined().find(field.id).await?.is_none());
    events.assert_dispatched_where::<FieldDeleted>(|event| event.field.id == field.id);

    Ok(())
}

#[laravel::test]
async fn binding_layout_section_and_position_round_trip_through_mcp(_app: Application) -> laravel::Result<()> {
    // Arrange
    posts().await?;
    let client = connect().await;

    // Act: create + attach fields with section and position
    client
        .call(
            "fields_create",
            json!({
                "name": "body",
                "content_type": "text",
                "resource": "posts",
                "binding": { "required": true, "section": "Content", "position": 1 },
            }),
        )
        .await
        .assert_ok();

    client
        .call(
            "fields_create",
            json!({
                "name": "headline",
                "content_type": "string",
                "resource": "posts",
                "binding": { "required": true, "section": "Content", "position": 0 },
            }),
        )
        .await
        .assert_ok();

    Field::factory()
        .state(|field, _| field.name("published_at").field_type("datetime"))
        .create()
        .await?;

    client
        .call(
            "fields_attach",
            json!({
                "field": "published_at",
                "resource": "posts",
                "section": "Metadata",
                "position": 2,
            }),
        )
        .await
        .assert_ok();

    client
        .call(
            "fields_update_binding",
            json!({
                "field": "published_at",
                "resource": "posts",
                "section": "Schedule",
                "position": 3,
            }),
        )
        .await
        .assert_ok();

    // Assert: resources_view returns fields in position order with section & position exposed
    let reply = client.call("resources_view", json!({ "resource": "posts" })).await;
    let viewed = reply.assert_ok();
    let fields = viewed["fields"].as_array().expect("fields array");
    let summary: Vec<(&str, Option<&str>, Option<i64>)> = fields
        .iter()
        .map(|entry| {
            (
                entry["name"].as_str().unwrap(),
                entry["join"]["section"].as_str(),
                entry["join"]["position"].as_i64(),
            )
        })
        .collect();

    assert_eq!(
        summary,
        vec![
            ("headline", Some("Content"), Some(0)),
            ("body", Some("Content"), Some(1)),
            ("published_at", Some("Schedule"), Some(3)),
        ]
    );

    // Invalid layout values are rejected
    client
        .call(
            "fields_update_binding",
            json!({
                "field": "published_at",
                "resource": "posts",
                "position": -1,
            }),
        )
        .await
        .assert_error_contains("position must be 0 or greater");

    Ok(())
}

#[laravel::test]
async fn creating_and_updating_a_field_can_set_sensitive(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    let created = client
        .call(
            "fields_create",
            json!({ "name": "api_key", "display_name": "API key", "sensitive": true }),
        )
        .await;
    client
        .call("fields_update", json!({ "field": "api_key", "display_name": "Secret" }))
        .await
        .assert_ok();
    let kept = Field::find_live_by_name_or_fail("api_key").await?;
    client
        .call("fields_update", json!({ "field": "api_key", "sensitive": false }))
        .await
        .assert_ok();

    // Assert
    assert_eq!(created.assert_ok()["field"]["sensitive"], true);
    assert!(kept.sensitive);
    let field = Field::find_live_by_name_or_fail("api_key").await?;
    assert!(!field.sensitive);
    assert_eq!(field.display_name.as_deref(), Some("Secret"));

    Ok(())
}

#[laravel::test]
async fn creating_a_sensitive_relation_or_unique_binding_is_refused(_app: Application) -> laravel::Result<()> {
    // Arrange
    posts().await?;
    let client = connect().await;

    // Act
    client
        .call(
            "fields_create",
            json!({
                "name": "owner",
                "content_type": "relation",
                "relation": { "resource": "posts", "type": "many-to-one" },
                "sensitive": true,
            }),
        )
        .await
        .assert_error_contains("relation fields cannot be sensitive");
    client
        .call(
            "fields_create",
            json!({
                "name": "api_key",
                "sensitive": true,
                "resource": "posts",
                "binding": { "unique": true },
            }),
        )
        .await
        .assert_error_contains("unique is not allowed on a sensitive field");
    client
        .call(
            "fields_create",
            json!({
                "name": "token",
                "sensitive": true,
                "resource": "posts",
                "binding": { "searchable": true },
            }),
        )
        .await
        .assert_error_contains("searchable is not allowed on a sensitive field");
    client
        .call(
            "fields_create",
            json!({
                "name": "secret",
                "sensitive": true,
                "resource": "posts",
                "binding": { "sortable": true },
            }),
        )
        .await
        .assert_error_contains("sortable is not allowed on a sensitive field");

    // Assert
    assert!(Field::find_live_by_name_or_fail("api_key").await.is_err());
    assert!(Field::find_live_by_name_or_fail("owner").await.is_err());

    Ok(())
}

#[laravel::test]
async fn resources_create_can_attach_a_sensitive_field(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    client
        .call(
            "resources_create",
            json!({
                "name": "vaults",
                "fields": [
                    { "name": "title", "required": true },
                    { "name": "api_key", "sensitive": true },
                ],
            }),
        )
        .await
        .assert_ok();

    // Assert
    let field = Field::find_live_by_name_or_fail("api_key").await?;
    assert!(field.sensitive);
    let viewed = client.call("fields_view", json!({ "field": "api_key" })).await;
    assert_eq!(viewed.assert_ok()["field"]["sensitive"], true);

    Ok(())
}
