use app::models::{Permission, Resource, Role};
use app::support::authz::Action;
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

async fn setup() -> laravel::Result<(Role, Resource)> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    Ok((role, resource))
}

#[laravel::test]
async fn granting_a_permission_stores_its_rules(_app: Application) -> laravel::Result<()> {
    // Arrange
    let (role, resource) = setup().await?;
    let client = connect().await;

    // Act
    let reply = client
        .call(
            "permissions_grant",
            json!({
                "role": "editor",
                "resource": "posts",
                "action": "read",
                "fields": ["title", "body"],
                "filters": [{ "field": "status", "operator": "eq", "value": "published" }],
                "description": "Published posts",
            }),
        )
        .await;
    reply.assert_ok();

    // Assert
    let permission = Permission::find_for(role.id, resource.id, Action::Read)
        .await?
        .expect("the permission was granted");
    assert_eq!(permission.field_names().unwrap(), ["title", "body"]);
    assert_eq!(permission.description.as_deref(), Some("Published posts"));
    assert!(permission.filters.is_some());

    Ok(())
}

#[laravel::test]
async fn granting_refuses_duplicates_unknown_actions_and_bad_payloads(app: Application) -> laravel::Result<()> {
    // Arrange
    setup().await?;
    let client = connect().await;
    let grant = json!({ "role": "editor", "resource": "posts", "action": "read", "fields": ["title"] });

    // Act
    client.call("permissions_grant", grant.clone()).await.assert_ok();
    client
        .call("permissions_grant", grant)
        .await
        .assert_error_contains("permission already exists");
    client
        .call(
            "permissions_grant",
            json!({ "role": "editor", "resource": "posts", "action": "publish", "fields": [] }),
        )
        .await
        .assert_error_contains("publish");
    client
        .call(
            "permissions_grant",
            json!({ "role": "editor", "resource": "posts", "action": "update", "fields": ["bad name"] }),
        )
        .await
        .assert_error_contains("invalid field name `bad name`");
    client
        .call(
            "permissions_grant",
            json!({ "role": "editor", "resource": "posts", "action": "delete", "fields": [], "filters": { "not": "an array" } }),
        )
        .await
        .assert_error();

    // Assert
    app.assert_database_count("_permissions", 1).await;

    Ok(())
}

#[laravel::test]
async fn granting_several_actions_at_once(app: Application) -> laravel::Result<()> {
    // Arrange
    let (role, resource) = setup().await?;
    let client = connect().await;

    // Act
    let reply = client
        .call(
            "permissions_grant",
            json!({
                "role": "editor",
                "resource": "posts",
                "action": ["read", "update"],
                "fields": ["title"],
            }),
        )
        .await;
    let granted = reply.assert_ok();

    // Assert
    assert_eq!(granted["permissions"].as_array().unwrap().len(), 2);
    assert!(granted.get("permission").is_none());
    assert!(
        Permission::find_for(role.id, resource.id, Action::Read)
            .await?
            .is_some()
    );
    assert!(
        Permission::find_for(role.id, resource.id, Action::Update)
            .await?
            .is_some()
    );
    app.assert_database_count("_permissions", 2).await;

    Ok(())
}

#[laravel::test]
async fn granting_duplicate_actions_writes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    setup().await?;
    let client = connect().await;

    // Act
    client
        .call(
            "permissions_grant",
            json!({ "role": "editor", "resource": "posts", "action": ["read", "read"], "fields": [] }),
        )
        .await
        .assert_error_contains("listed more than once");
    client
        .call(
            "permissions_grant",
            json!({ "role": "editor", "resource": "posts", "action": [], "fields": [] }),
        )
        .await
        .assert_error_contains("at least one action");

    // Assert
    app.assert_database_count("_permissions", 0).await;

    Ok(())
}

#[laravel::test]
async fn updating_a_permission_keeps_what_is_not_given_and_clears_with_an_empty_array(
    _app: Application,
) -> laravel::Result<()> {
    // Act
    let (role, resource) = setup().await?;
    let client = connect().await;
    let created = client
        .call(
            "permissions_grant",
            json!({
                "role": "editor",
                "resource": "posts",
                "action": "read",
                "fields": ["title"],
                "filters": [{ "field": "status", "operator": "eq", "value": "published" }],
            }),
        )
        .await;
    let id = created.assert_ok()["permission"]["id"].as_str().unwrap().to_string();

    client
        .call("permissions_update", json!({ "id": id, "fields": ["title", "body"] }))
        .await
        .assert_ok();

    // Assert
    let permission = Permission::find_for(role.id, resource.id, Action::Read).await?.unwrap();
    assert_eq!(permission.field_names().unwrap(), ["title", "body"]);
    assert!(permission.filters.is_some());

    // Act
    client
        .call("permissions_update", json!({ "id": id, "filters": [] }))
        .await
        .assert_ok();

    // Assert
    let permission = Permission::find_for(role.id, resource.id, Action::Read).await?.unwrap();
    assert_eq!(permission.filters, None);

    Ok(())
}

#[laravel::test]
async fn permissions_are_listed_by_role_and_resource_and_revoked(app: Application) -> laravel::Result<()> {
    // Arrange
    let (role, resource) = setup().await?;
    let other = Resource::factory()
        .state(|resource, _| resource.name("pages"))
        .create()
        .await?;
    role.give_permission_to(&resource, Action::Read, vec!["title".into()], None, None, None)
        .await?;
    role.give_permission_to(&other, Action::Read, vec!["title".into()], None, None, None)
        .await?;
    let client = connect().await;

    // Act
    let all = client.call("permissions_list", json!({})).await;
    assert_eq!(all.assert_ok()["count"], 2);

    let posts = client
        .call("permissions_list", json!({ "resource": "posts", "role": "editor" }))
        .await;
    assert_eq!(posts.assert_ok()["count"], 1);
    assert_eq!(posts.value["permissions"][0]["resource"], "posts");
    assert_eq!(posts.value["permissions"][0]["role"], "editor");

    let id = posts.value["permissions"][0]["id"].as_str().unwrap();
    client.call("permissions_view", json!({ "id": id })).await.assert_ok();
    client.call("permissions_revoke", json!({ "id": id })).await.assert_ok();

    app.assert_database_count("_permissions", 1).await;
    client
        .call("permissions_view", json!({ "id": "not-an-id" }))
        .await
        .assert_error_contains("is not a permission id");

    Ok(())
}
