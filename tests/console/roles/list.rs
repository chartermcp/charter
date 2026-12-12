use app::models::Role;
use laravel::testing::prelude::*;

#[laravel::test]
async fn listing_roles_prints_their_details(app: Application) -> laravel::Result<()> {
    let editor = Role::factory()
        .state(|role, _| role.name("editor").description("Can edit content"))
        .create()
        .await?;

    app.command("roles:list")
        .await
        .assert_successful()
        .assert_output_contains(&editor.name)
        .assert_output_contains("Can edit content")
        .assert_output_contains(&editor.id.to_string());

    Ok(())
}

#[laravel::test]
async fn listing_roles_with_none_offers_to_create_one(app: Application) -> laravel::Result<()> {
    app.command("roles:list")
        .expects_confirmation("Create a new role?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No roles found.");

    Ok(())
}

#[laravel::test]
async fn accepting_the_empty_list_prompt_creates_a_role(app: Application) -> laravel::Result<()> {
    app.command("roles:list")
        .expects_confirmation("Create a new role?", true)
        .expects_question("Name of the role", "editor")
        .expects_question("Description of the role", "")
        .expects_confirmation("Create role `editor`?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Role editor created successfully");

    assert!(Role::find_live_by_name("editor").await?.is_some());

    Ok(())
}
