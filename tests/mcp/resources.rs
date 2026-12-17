use app::events::{FieldCreated, ResourceCreated, ResourceDeleted, ResourceDisabled, ResourceEnabled};
use app::models::{Field, Resource};
use laravel::event;
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

#[laravel::test]
async fn creating_a_resource_persists_it_and_dispatches_an_event(_app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();
    let client = connect().await;

    // Act
    let reply = client
        .call(
            "resources_create",
            json!({ "name": "posts", "description": "Blog posts", "read_only": true }),
        )
        .await;

    // Assert
    assert_eq!(reply.assert_ok()["resource"]["name"], "posts");

    let resource = Resource::find_live_by_name_or_fail("posts").await?;
    assert!(resource.enabled);
    assert!(resource.read_only);
    assert!(!resource.allow_anonymous_access);
    assert_eq!(resource.description.as_deref(), Some("Blog posts"));

    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.id == resource.id);

    Ok(())
}

#[laravel::test]
async fn creating_a_resource_with_a_bad_name_reports_the_reason(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();
    let client = connect().await;

    // Act
    for (name, reason) in [
        ("bad name!", "Name can only contain letters, digits, and underscores"),
        ("_internal", "Names starting with `_` are reserved for system tables"),
        ("auth_users", "`auth_users` is a reserved resource name"),
    ] {
        client
            .call("resources_create", json!({ "name": name }))
            .await
            .assert_error_contains(reason);
    }

    // Assert
    app.assert_database_count("_resources", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn creating_a_resource_with_fields_attaches_new_and_reused_fields(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;
    client
        .call(
            "fields_create",
            json!({
                "name": "status",
                "content_type": "enum",
                "enum_values": ["draft", "published"],
                "display_name": "Status",
            }),
        )
        .await
        .assert_ok();
    let events = event::fake();

    // Act
    let reply = client
        .call(
            "resources_create",
            json!({
                "name": "posts",
                "fields": [
                    { "name": "slug", "generated_from": { "transform": "slug", "field": "title" } },
                    { "name": "title", "content_type": "string", "required": true, "searchable": true },
                    {
                        "name": "status",
                        "content_type": "enum",
                        "enum_values": ["draft", "published"],
                        "display_name": "Ignored",
                        "sortable": true,
                    },
                    {
                        "name": "parent",
                        "content_type": "relation",
                        "relation": { "resource": "posts", "type": "many-to-one" },
                    },
                ],
            }),
        )
        .await;
    let created = reply.assert_ok();

    // Assert
    assert_eq!(created["resource"]["name"], "posts");
    assert_eq!(created["fields"].as_array().unwrap().len(), 4);

    let resource = Resource::find_live_by_name_or_fail("posts").await?;
    let bound = resource.fields().joined().get().await?;
    let slug = bound.iter().find(|field| field.name == "slug").unwrap();
    let title = bound.iter().find(|field| field.name == "title").unwrap();
    let status = bound.iter().find(|field| field.name == "status").unwrap();
    assert!(slug.join.generated_from.is_some());
    assert!(title.join.required);
    assert!(title.join.searchable);
    assert!(status.join.sortable);
    assert_eq!(
        Field::find_live_by_name_or_fail("status")
            .await?
            .display_name
            .as_deref(),
        Some("Status")
    );
    assert_eq!(
        Field::find_live_by_name_or_fail("parent").await?.relations,
        Some(json!({ "resource": "posts", "type": "many-to-one" }))
    );

    events.assert_dispatched_times::<ResourceCreated>(1);
    events.assert_dispatched_times::<FieldCreated>(3);

    Ok(())
}

#[laravel::test]
async fn creating_a_resource_with_bad_fields_writes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let events = event::fake();
    let client = connect().await;

    // Act
    client
        .call(
            "resources_create",
            json!({
                "name": "posts",
                "fields": [
                    { "name": "title" },
                    { "name": "views", "content_type": "number", "validations": { "min_length": 1 } },
                ],
            }),
        )
        .await
        .assert_error_contains("min_length");
    client
        .call(
            "resources_create",
            json!({ "name": "posts", "fields": [{ "name": "title" }, { "name": "title" }] }),
        )
        .await
        .assert_error_contains("listed more than once");

    // Assert
    app.assert_database_count("_resources", 0).await;
    app.assert_database_count("_fields", 0).await;
    events.assert_nothing_dispatched();

    // Act
    client
        .call("fields_create", json!({ "name": "title" }))
        .await
        .assert_ok();
    client
        .call(
            "resources_create",
            json!({ "name": "posts", "fields": [{ "name": "title", "content_type": "number" }] }),
        )
        .await
        .assert_error_contains("already exists as `string`");

    // Assert
    app.assert_database_count("_resources", 0).await;
    assert_eq!(Field::find_live_by_name_or_fail("title").await?.field_type, "string");

    Ok(())
}

#[laravel::test]
async fn resources_are_found_by_name_or_id(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    let by_name = client.call("resources_view", json!({ "resource": "posts" })).await;
    let by_id = client
        .call("resources_view", json!({ "resource": resource.id.to_string() }))
        .await;

    // Assert
    assert_eq!(by_name.assert_ok()["resource"]["id"], resource.id.to_string());
    assert_eq!(by_id.assert_ok()["resource"]["name"], "posts");

    // Act
    client
        .call("resources_view", json!({ "resource": "ghosts" }))
        .await
        .assert_error_contains("ghosts");

    let list = client.call("resources_list", json!({})).await;
    assert_eq!(list.assert_ok()["count"], 1);

    Ok(())
}

#[laravel::test]
async fn disabling_and_enabling_a_resource_dispatch_events_once(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let events = event::fake();
    let client = connect().await;

    // Act
    client
        .call("resources_disable", json!({ "resource": "posts" }))
        .await
        .assert_ok();
    let again = client.call("resources_disable", json!({ "resource": "posts" })).await;
    assert!(
        again.assert_ok()["message"]
            .as_str()
            .unwrap()
            .contains("already disabled")
    );

    // Assert
    assert!(!Resource::find_live_or_fail(resource.id).await?.enabled);
    events.assert_dispatched_times::<ResourceDisabled>(1);

    // Act
    client
        .call("resources_enable", json!({ "resource": "posts" }))
        .await
        .assert_ok();

    // Assert
    assert!(Resource::find_live_or_fail(resource.id).await?.enabled);
    events.assert_dispatched_times::<ResourceEnabled>(1);

    Ok(())
}

#[laravel::test]
async fn deleting_a_resource_soft_deletes_it_and_dispatches_an_event(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let events = event::fake();
    let client = connect().await;

    // Act
    client
        .call("resources_delete", json!({ "resource": "posts" }))
        .await
        .assert_ok();

    // Assert
    assert!(Resource::find_live_or_fail(resource.id).await.is_err());
    events.assert_dispatched_where::<ResourceDeleted>(|event| event.resource.id == resource.id);

    Ok(())
}
