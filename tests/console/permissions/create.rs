use app::models::{Permission, Resource, Role};
use app::support::authz::Action;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn granting_a_permission_with_filters_and_checks(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("user")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    let filters = json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]).to_string();
    let checks = json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]).to_string();

    app.command(&format!("permissions:create {} {} create", role.id, resource.id))
        .expects_question("Fields (comma-separated, or [] for none)", "title,body,author_id")
        .expects_question("Filters JSON array (leave blank for none)", &filters)
        .expects_question("Checks JSON array (leave blank for none)", &checks)
        .expects_question("Description of the permission", "Users can create their own posts")
        .expects_confirmation("Grant this permission?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Granted create on posts");

    let permission = Permission::find_for(role.id, resource.id, Action::Create)
        .await?
        .expect("permission should exist");

    assert_eq!(
        permission.field_names().unwrap(),
        vec!["title".to_string(), "body".to_string(), "author_id".to_string()]
    );
    assert_eq!(
        permission.filters,
        Some(json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]))
    );
    assert_eq!(
        permission.checks,
        Some(json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]))
    );
    assert_eq!(
        permission.description.as_deref(),
        Some("Users can create their own posts")
    );

    Ok(())
}

#[laravel::test]
async fn granting_a_duplicate_permission_fails(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("user")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    role.give_permission_to(&resource, Action::Read, vec!["title".to_string()], None, None, None)
        .await?;

    app.command(&format!("permissions:create {} {} read", role.id, resource.id))
        .await
        .assert_failed()
        .assert_error_output_contains("already exists");

    Ok(())
}

#[laravel::test]
async fn granting_with_invalid_field_slug_fails(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("user")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    app.command(&format!("permissions:create {} {} read", role.id, resource.id))
        .expects_question("Fields (comma-separated, or [] for none)", "bad-name")
        .await
        .assert_failed()
        .assert_error_output_contains("letters, digits, and underscores");

    Ok(())
}

#[laravel::test]
async fn granting_with_invalid_filters_fails(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("user")).create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    let filters = json!([{ "field": "author_id", "operator": "contains", "value": "x" }]).to_string();

    app.command(&format!("permissions:create {} {} read", role.id, resource.id))
        .expects_question("Fields (comma-separated, or [] for none)", "title")
        .expects_question("Filters JSON array (leave blank for none)", &filters)
        .expects_question("Checks JSON array (leave blank for none)", "")
        .expects_question("Description of the permission", "")
        .await
        .assert_failed()
        .assert_error_output_contains("unsupported filter operator");

    Ok(())
}
