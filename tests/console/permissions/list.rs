use app::models::{Resource, Role};
use app::support::authz::Action;
use laravel::testing::prelude::*;

#[laravel::test]
async fn listing_permissions_shows_fields_as_a_readable_list(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    role.give_permission_to(
        &resource,
        Action::Read,
        vec!["title".to_string(), "body".to_string()],
        None,
        None,
        Some("Editors read posts".to_string()),
    )
    .await?;

    app.command("permissions:list")
        .await
        .assert_successful()
        .assert_output_contains("editor")
        .assert_output_contains("posts")
        .assert_output_contains("read")
        .assert_output_contains("Editors read posts")
        .assert_output_contains("title, body");

    Ok(())
}

#[laravel::test]
async fn listing_permissions_with_none_offers_to_create_one(app: Application) -> laravel::Result<()> {
    app.command("permissions:list")
        .expects_confirmation("Create a new permission?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No permissions found.");

    Ok(())
}

#[laravel::test]
async fn permissions_of_deleted_resources_are_not_listed(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let mut resource = Resource::factory().create().await?;
    role.give_permission_to(&resource, Action::Read, vec!["title".to_string()], None, None, None)
        .await?;
    resource.soft_delete().await?;

    app.command("permissions:list")
        .expects_confirmation("Create a new permission?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No permissions found.");

    Ok(())
}
