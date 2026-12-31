use app::models::{Role, User};
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

#[laravel::test]
async fn updating_a_user_changes_details_and_syncs_roles(_app: Application) -> laravel::Result<()> {
    // Arrange
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    Role::factory().state(|role, _| role.name("admin")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    user.assign_role(&editor).await?;
    let client = connect().await;

    // Act
    let reply = client
        .call(
            "users_update",
            json!({ "user": "ada@example.com", "name": "Ada", "email": "ADA@Example.org", "roles": ["admin"] }),
        )
        .await;

    // Assert
    let updated = &reply.assert_ok()["user"];
    assert_eq!(updated["email"], "ada@example.org");
    assert_eq!(updated["roles"][0]["name"], "admin");
    assert!(updated.get("password").is_none());

    assert!(user.has_role("admin").await?);
    assert!(!user.has_role("editor").await?);

    Ok(())
}

#[laravel::test]
async fn updating_a_user_rejects_a_taken_email(_app: Application) -> laravel::Result<()> {
    // Arrange
    User::factory()
        .state(|user, _| user.email("taken@example.com"))
        .create()
        .await?;
    User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call(
            "users_update",
            json!({ "user": "ada@example.com", "email": "taken@example.com" }),
        )
        .await
        .assert_error_contains("is already taken");

    Ok(())
}

#[laravel::test]
async fn users_are_listed_with_their_roles_and_never_their_passwords(_app: Application) -> laravel::Result<()> {
    // Arrange
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory().create().await?;
    user.assign_role(&editor).await?;
    let client = connect().await;

    // Act
    let reply = client.call("users_list", json!({})).await;

    // Assert
    let listed = &reply.assert_ok()["users"][0];
    assert_eq!(listed["roles"][0]["name"], "editor");
    assert!(!reply.text.contains("password"));

    Ok(())
}

#[laravel::test]
async fn listed_users_match_the_single_user_view(_app: Application) -> laravel::Result<()> {
    // Arrange
    let user = User::factory().create().await?;
    for name in ["writer", "editor"] {
        let role = Role::factory().state(move |role, _| role.name(name)).create().await?;
        user.assign_role(&role).await?;
    }
    let mut gone = Role::factory().state(|role, _| role.name("gone")).create().await?;
    user.assign_role(&gone).await?;
    gone.soft_delete().await?;
    let client = connect().await;

    // Act
    let listed = client.call("users_list", json!({})).await;
    let viewed = client.call("users_view", json!({ "user": user.email })).await;

    // Assert
    let listed = &listed.assert_ok()["users"][0];
    assert_eq!(listed, &viewed.assert_ok()["user"]);
    assert_eq!(listed["roles"][0]["name"], "editor");
    assert_eq!(listed["roles"].as_array().map(Vec::len), Some(2));

    Ok(())
}
