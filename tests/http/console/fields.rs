use app::actions::fields::{self, Binding, FieldInput};
use app::actions::resources::{self, NewResource};
use app::models::{Field, Resource};
use laravel::testing::prelude::*;
use serde_json::Value;

use super::create_admin;

async fn relation(name: &'static str, relations: Value) -> laravel::Result<Field> {
    Field::factory()
        .state(move |field, _| {
            field
                .name(name)
                .field_type("relation")
                .content_type("relation")
                .relations(Some(relations.clone()))
        })
        .create()
        .await
}

#[laravel::test]
async fn saving_a_relation_keeps_its_alias(app: Application) -> laravel::Result<()> {
    // Arrange
    let (admin, _) = create_admin().await?;
    let field = relation(
        "owner_id",
        json!({ "resource": "auth_users", "type": "many-to-one", "name": "owner" }),
    )
    .await?;

    // Act
    app.patch(format!("/console/fields/{}", field.id))
        .acting_as(&admin)
        .json(json!({
            "name": "owner_id",
            "field_type": "relation",
            "relation_resource": "auth_users",
            "relation_type": "one-to-one",
            "relation_on_delete": "restrict",
        }))
        .await
        .assert_redirect_to("/console/fields");

    // Assert
    assert_eq!(
        Field::find_live_or_fail(field.id).await?.relations,
        Some(json!({ "resource": "auth_users", "type": "one-to-one", "name": "owner", "onDelete": "restrict" }))
    );

    Ok(())
}

#[laravel::test]
async fn legacy_relations_reach_the_editor_in_the_current_shape(app: Application) -> laravel::Result<()> {
    // Arrange
    let (admin, _) = create_admin().await?;
    relation("owners", json!({ "target": "auth_users", "cardinality": "to-many" })).await?;

    // Act & Assert
    app.get("/console/fields")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals(
            "fields.0.relations",
            json!({ "resource": "auth_users", "type": "one-to-many" }),
        );

    Ok(())
}

async fn posts() -> laravel::Result<Resource> {
    resources::create(NewResource {
        name: String::from("posts"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await
}

#[laravel::test]
async fn editing_a_binding_changes_only_the_shared_labels(app: Application) -> laravel::Result<()> {
    // Arrange
    let (admin, _) = create_admin().await?;
    let resource = posts().await?;
    let relations = json!({ "resource": "auth_users", "type": "many-to-one", "name": "owner" });
    let field = fields::create(FieldInput {
        name: String::from("owner_id"),
        content_type: Some(String::from("relation")),
        description: Some(String::from("Who owns it")),
        relations: Some(relations.clone()),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&field, &resource, Binding::default()).await?;

    // Act
    app.patch("/console/resources/posts/fields/owner_id")
        .acting_as(&admin)
        .json(json!({ "display_name": "Owner", "description": "", "enum_values": [] }))
        .await
        .assert_redirect_to("/console/resources/posts");

    // Assert
    let field = Field::find_live_or_fail(field.id).await?;
    assert_eq!(field.display_name.as_deref(), Some("Owner"));
    assert_eq!(field.description, None);
    assert_eq!(field.field_type, "relation");
    assert_eq!(field.relations, Some(relations));

    Ok(())
}
