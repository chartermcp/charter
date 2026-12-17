use app::models::{Permission, Resource, Role, User};
use app::support::authz::Action;
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

#[laravel::test]
async fn creating_a_role_rejects_duplicates_and_bad_names(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    client
        .call(
            "roles_create",
            json!({ "name": "editor", "description": "Writes things" }),
        )
        .await
        .assert_ok();

    // Assert
    let role = Role::find_live_by_name("editor").await?.expect("the role exists");
    assert_eq!(role.description.as_deref(), Some("Writes things"));

    // Act
    client
        .call("roles_create", json!({ "name": "editor" }))
        .await
        .assert_error_contains("role `editor` already exists");
    client
        .call("roles_create", json!({ "name": "not valid" }))
        .await
        .assert_error_contains("Name can only contain letters, digits, and underscores");

    Ok(())
}

#[laravel::test]
async fn updating_a_role_keeps_what_is_not_given(_app: Application) -> laravel::Result<()> {
    // Act
    let client = connect().await;
    client
        .call(
            "roles_create",
            json!({ "name": "editor", "description": "Writes things" }),
        )
        .await
        .assert_ok();

    client
        .call("roles_update", json!({ "role": "editor", "name": "writer" }))
        .await
        .assert_ok();

    // Assert
    let role = Role::find_live_by_name("writer").await?.expect("the role was renamed");
    assert_eq!(role.description.as_deref(), Some("Writes things"));

    // Act
    client
        .call("roles_update", json!({ "role": "writer", "description": "" }))
        .await
        .assert_ok();

    // Assert
    assert_eq!(Role::find_live_or_fail(role.id).await?.description, None);

    Ok(())
}

#[laravel::test]
async fn a_role_is_assigned_to_and_revoked_from_a_user(_app: Application) -> laravel::Result<()> {
    // Arrange
    Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call("roles_assign", json!({ "role": "editor", "user": "ada@example.com" }))
        .await
        .assert_ok();
    assert!(user.has_role("editor").await?);

    let again = client
        .call("roles_assign", json!({ "role": "editor", "user": user.id.to_string() }))
        .await;
    assert!(
        again.assert_ok()["message"]
            .as_str()
            .unwrap()
            .contains("already has role")
    );

    client
        .call("roles_revoke", json!({ "role": "editor", "user": "ada@example.com" }))
        .await
        .assert_ok();
    assert!(!user.has_role("editor").await?);

    Ok(())
}

#[laravel::test]
async fn deleting_a_role_hides_it(_app: Application) -> laravel::Result<()> {
    // Arrange
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let client = connect().await;

    // Act
    client
        .call("roles_delete", json!({ "role": "editor" }))
        .await
        .assert_ok();

    assert!(Role::find_live_or_fail(role.id).await.is_err());
    client
        .call("roles_view", json!({ "role": "editor" }))
        .await
        .assert_error_contains("no role `editor`");

    Ok(())
}

#[laravel::test]
async fn creating_a_role_can_grant_permissions_and_assign_users(_app: Application) -> laravel::Result<()> {
    // Arrange
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call(
            "roles_create",
            json!({
                "name": "editor",
                "permissions": [{ "resource": "ghosts", "action": "read", "fields": [] }],
            }),
        )
        .await
        .assert_error_contains("no resource `ghosts`");
    assert!(Role::find_live_by_name("editor").await?.is_none());

    let reply = client
        .call(
            "roles_create",
            json!({
                "name": "editor",
                "users": ["ada@example.com"],
                "permissions": [{
                    "resource": "posts",
                    "action": ["read", "update"],
                    "fields": ["title"],
                }],
            }),
        )
        .await;
    let created = reply.assert_ok();

    // Assert
    assert_eq!(created["role"]["name"], "editor");
    assert_eq!(created["permissions"].as_array().unwrap().len(), 2);
    assert_eq!(created["assignments"][0]["user"], "ada@example.com");
    assert_eq!(created["assignments"][0]["assigned"], true);
    assert!(user.has_role("editor").await?);

    let role = Role::find_live_by_name("editor").await?.unwrap();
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

    Ok(())
}

#[laravel::test]
async fn assigning_and_revoking_a_role_for_several_users(_app: Application) -> laravel::Result<()> {
    // Arrange
    Role::factory().state(|role, _| role.name("editor")).create().await?;
    let ada = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let bea = User::factory()
        .state(|user, _| user.email("bea@example.com"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call(
            "roles_assign",
            json!({ "role": "editor", "user": ["ada@example.com", "ghost@example.com"] }),
        )
        .await
        .assert_error_contains("no user `ghost@example.com`");
    assert!(!ada.has_role("editor").await?);

    let assigned = client
        .call(
            "roles_assign",
            json!({ "role": "editor", "user": ["ada@example.com", "bea@example.com"] }),
        )
        .await;
    let assigned = assigned.assert_ok();

    // Assert
    assert_eq!(assigned["assignments"].as_array().unwrap().len(), 2);
    assert!(ada.has_role("editor").await?);
    assert!(bea.has_role("editor").await?);

    // Act
    let again = client
        .call(
            "roles_assign",
            json!({ "role": "editor", "user": ["ada@example.com", "bea@example.com"] }),
        )
        .await;
    assert_eq!(again.assert_ok()["assignments"][0]["assigned"], false);

    let revoked = client
        .call(
            "roles_revoke",
            json!({ "role": "editor", "user": ["ada@example.com", "bea@example.com"] }),
        )
        .await;
    let revoked = revoked.assert_ok();

    // Assert
    assert_eq!(revoked["revocations"][0]["revoked"], true);
    assert_eq!(revoked["revocations"][1]["revoked"], true);
    assert!(!ada.has_role("editor").await?);
    assert!(!bea.has_role("editor").await?);

    let missing = client
        .call("roles_revoke", json!({ "role": "editor", "user": ["ada@example.com"] }))
        .await;
    assert_eq!(missing.assert_ok()["revocations"][0]["revoked"], false);

    Ok(())
}
