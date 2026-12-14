use app::models::{Field, Permission, Resource, Role};
use app::support::authz::Action;
use laravel::testing::prelude::*;

#[laravel::test]
async fn updating_a_permission_selects_fields_from_the_resource(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    for name in ["title", "body"] {
        let name = name.to_string();
        let field = Field::factory()
            .state(move |field, _| field.name(name.clone()))
            .create()
            .await?;
        resource.fields().attach(&field).await?;
    }

    let permission = role
        .give_permission_to(&resource, Action::Read, vec!["title".to_string()], None, None, None)
        .await?;

    app.command(&format!("permissions:update {}", permission.id))
        .expects_multiselect("Fields", ["body"])
        .expects_question("Filters JSON array (leave blank to clear)", "")
        .expects_question("Checks JSON array (leave blank to clear)", "")
        .expects_question("Description of the permission", "")
        .expects_confirmation("Update this permission?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("updated successfully");

    let permission = Permission::query()
        .filter(Permission::id.eq(permission.id))
        .first_or_fail()
        .await?;

    assert_eq!(permission.field_names().unwrap(), vec!["body".to_string()]);

    Ok(())
}
