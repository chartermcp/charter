use app::models::Role;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_role_via_prompts_persists_it(app: Application) -> laravel::Result<()> {
    app.command("roles:create")
        .expects_question("Name of the role", "editor")
        .expects_question("Description of the role", "Can edit content")
        .expects_confirmation("Create role `editor`?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Role editor created successfully");

    let role = Role::query()
        .filter(Role::name.eq("editor") & Role::deleted_at.is_null())
        .first_or_fail()
        .await?;

    assert_eq!(role.name, "editor");
    assert_eq!(role.description.as_deref(), Some("Can edit content"));

    Ok(())
}

#[laravel::test]
async fn creating_a_role_with_cli_argument_skips_name_prompt(app: Application) -> laravel::Result<()> {
    app.command("roles:create admin 'Site administrators'")
        .expects_confirmation("Create role `admin`?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Role admin created successfully");

    let role = Role::find_live_by_name("admin").await?.expect("role exists");
    assert_eq!(role.description.as_deref(), Some("Site administrators"));

    Ok(())
}

#[laravel::test]
async fn creating_a_duplicate_role_fails(app: Application) -> laravel::Result<()> {
    Role::factory().state(|role, _| role.name("user")).create().await?;

    app.command("roles:create user")
        .await
        .assert_failed()
        .assert_error_output_contains("already exists");

    Ok(())
}

#[laravel::test]
async fn creating_rejects_an_invalid_role_slug(app: Application) -> laravel::Result<()> {
    app.command("roles:create my-role")
        .await
        .assert_failed()
        .assert_error_output_contains("letters, digits, and underscores");

    Ok(())
}

#[laravel::test]
async fn creating_a_duplicate_role_in_another_spelling_fails(app: Application) -> laravel::Result<()> {
    Role::factory().state(|role, _| role.name("user")).create().await?;

    app.command("roles:create User_")
        .await
        .assert_failed()
        .assert_error_output_contains("role `user` already exists");

    Ok(())
}
