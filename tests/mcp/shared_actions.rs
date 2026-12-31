use app::actions::fields::{self, Binding};
use app::models::{Field, Permission, Resource, Role, User, Webhook};
use app::support::authz::Action;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

async fn resource(name: &'static str) -> laravel::Result<Resource> {
    Resource::factory()
        .state(move |resource, _| resource.name(name))
        .create()
        .await
}

async fn role(name: &'static str) -> laravel::Result<Role> {
    Role::factory().state(move |role, _| role.name(name)).create().await
}

async fn field(name: &'static str) -> laravel::Result<Field> {
    Field::factory().state(move |field, _| field.name(name)).create().await
}

async fn grant(role: &Role, resource: &Resource) -> laravel::Result<Permission> {
    role.give_permission_to(resource, Action::Read, vec![String::from("title")], None, None, None)
        .await
}

#[laravel::test]
async fn permission_lists_skip_deleted_roles_and_resources(_app: Application) -> laravel::Result<()> {
    // Arrange
    let editor = role("editor").await?;
    let mut gone_role = role("gone").await?;
    let posts = resource("posts").await?;
    let mut gone_resource = resource("drafts").await?;
    let kept = grant(&editor, &posts).await?;
    grant(&gone_role, &posts).await?;
    grant(&editor, &gone_resource).await?;
    gone_role.soft_delete().await?;
    gone_resource.soft_delete().await?;
    let client = connect().await;

    // Act
    let listed = client.call("permissions_list", json!({})).await;
    let viewed = client.call("roles_view", json!({ "role": "editor" })).await;

    // Assert
    let listed = listed.assert_ok();
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["permissions"][0]["id"], kept.id.to_string());
    assert_eq!(listed["permissions"][0]["role"], "editor");
    assert_eq!(listed["permissions"][0]["resource"], "posts");
    assert_eq!(viewed.assert_ok()["permissions"].as_array().map(Vec::len), Some(1));

    Ok(())
}

#[laravel::test]
async fn a_failed_assignment_rolls_back_the_new_role_and_its_grants(_app: Application) -> laravel::Result<()> {
    // Arrange
    resource("posts").await?;
    let user = User::factory().create().await?;
    db::query!("ALTER TABLE _ledger_entries ADD CONSTRAINT reject_assign CHECK (action <> 'role.assigned') NOT VALID")
        .statement()
        .await?;
    let client = connect().await;

    // Act
    client
        .call(
            "roles_create",
            json!({
                "name": "editor",
                "users": [user.email],
                "permissions": [{ "resource": "posts", "action": "read", "fields": ["title"] }],
            }),
        )
        .await
        .assert_error();

    // Assert
    assert!(Role::find_live_by_name("editor").await?.is_none());
    assert_eq!(Permission::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn role_grants_are_checked_against_sensitive_fields(_app: Application) -> laravel::Result<()> {
    // Arrange
    let posts = resource("posts").await?;
    let secret = Field::factory()
        .state(|field, _| field.name("secret").sensitive(true))
        .create()
        .await?;
    fields::attach(&secret, &posts, Binding::default()).await?;
    let client = connect().await;

    // Act & Assert
    client
        .call(
            "roles_create",
            json!({
                "name": "editor",
                "permissions": [{
                    "resource": "posts",
                    "action": "read",
                    "fields": ["secret"],
                    "filters": [{ "field": "secret", "operator": "eq", "value": "x" }],
                }],
            }),
        )
        .await
        .assert_error_contains("filters cannot name sensitive field `secret`");

    Ok(())
}

#[laravel::test]
async fn lookups_normalize_names_the_way_writes_do(_app: Application) -> laravel::Result<()> {
    // Arrange
    resource("blog_posts").await?;
    role("editor").await?;
    field("Title").await?;
    Webhook::factory()
        .state(|webhook, _| webhook.name("notify"))
        .create()
        .await?;
    let client = connect().await;

    // Act & Assert
    client
        .call("resources_view", json!({ "resource": "Blog__Posts" }))
        .await
        .assert_ok();
    client.call("roles_view", json!({ "role": "Editor" })).await.assert_ok();
    client
        .call("webhooks_view", json!({ "webhook": "Notify" }))
        .await
        .assert_ok();
    client
        .call("roles_create", json!({ "name": "Editor" }))
        .await
        .assert_error_contains("role `editor` already exists");
    client
        .call("fields_view", json!({ "field": "Title" }))
        .await
        .assert_ok();
    client
        .call("fields_view", json!({ "field": "title" }))
        .await
        .assert_error();

    Ok(())
}

#[laravel::test]
async fn lists_come_back_sorted_by_name(_app: Application) -> laravel::Result<()> {
    // Arrange
    for name in ["zeta", "alpha"] {
        resource(name).await?;
        field(name).await?;
        Webhook::factory()
            .state(move |webhook, _| webhook.name(name))
            .create()
            .await?;
    }
    let client = connect().await;

    // Act & Assert
    for (tool, key) in [
        ("resources_list", "resources"),
        ("fields_list", "fields"),
        ("webhooks_list", "webhooks"),
    ] {
        let reply = client.call(tool, json!({})).await;
        assert_eq!(reply.assert_ok()[key][0]["name"], "alpha", "{tool}");
    }

    Ok(())
}

#[laravel::test]
async fn bindings_are_live_and_in_display_order(_app: Application) -> laravel::Result<()> {
    // Arrange
    let posts = resource("posts").await?;
    let mut gone = resource("gone").await?;
    let at = |position| Binding {
        position,
        ..Binding::default()
    };
    let alpha = field("alpha").await?;
    let beta = field("beta").await?;
    let mut deleted = field("deleted").await?;
    fields::attach(&alpha, &posts, at(None)).await?;
    fields::attach(&beta, &posts, at(Some(1))).await?;
    fields::attach(&deleted, &posts, at(Some(0))).await?;
    fields::attach(&alpha, &gone, at(Some(0))).await?;
    deleted.soft_delete().await?;
    gone.soft_delete().await?;
    let client = connect().await;

    // Act
    let viewed = client.call("resources_view", json!({ "resource": "posts" })).await;
    let bound = client.call("fields_view", json!({ "field": "alpha" })).await;

    // Assert
    let viewed = &viewed.assert_ok()["fields"];
    assert_eq!(viewed.as_array().map(Vec::len), Some(2));
    assert_eq!(viewed[0]["name"], "beta");
    assert_eq!(viewed[1]["name"], "alpha");
    let bound = &bound.assert_ok()["resources"];
    assert_eq!(bound.as_array().map(Vec::len), Some(1));
    assert_eq!(bound[0]["name"], "posts");

    Ok(())
}

#[laravel::test]
async fn patching_a_field_keeps_and_upgrades_a_legacy_relation(_app: Application) -> laravel::Result<()> {
    // Arrange
    let owner = Field::factory()
        .state(|field, _| {
            field
                .name("owner")
                .field_type("relation")
                .content_type("relation")
                .relations(Some(json!({ "target": "auth_users", "cardinality": "to-one" })))
        })
        .create()
        .await?;
    let client = connect().await;

    // Act
    client
        .call(
            "fields_update",
            json!({ "field": "owner", "description": "Who owns it" }),
        )
        .await
        .assert_ok();

    // Assert
    let owner = Field::find_live_or_fail(owner.id).await?;
    assert_eq!(owner.description.as_deref(), Some("Who owns it"));
    assert_eq!(
        owner.relations,
        Some(json!({ "resource": "auth_users", "type": "many-to-one" }))
    );

    Ok(())
}

#[laravel::test]
async fn the_relation_schema_keeps_its_shape(_app: Application) -> laravel::Result<()> {
    // Arrange
    let client = connect().await;

    // Act
    let tool = client
        .tools()
        .await
        .into_iter()
        .find(|tool| tool.name == "fields_update")
        .expect("fields_update is offered");
    let definitions = &tool.input_schema["$defs"];

    // Assert
    assert_eq!(
        definitions["RelationKind"],
        json!({ "type": "string", "enum": ["many-to-one", "one-to-one", "one-to-many", "many-to-many"] })
    );
    assert_eq!(
        definitions["OnDelete"],
        json!({ "type": "string", "enum": ["cascade", "restrict", "none"] })
    );
    assert_eq!(definitions["Relation"]["required"], json!(["resource", "type"]));
    assert_eq!(
        definitions["Relation"]["description"],
        "A relation field's link to another resource."
    );

    Ok(())
}
