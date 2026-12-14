use app::models::{Role, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn assigning_with_no_roles_offers_to_create_one(app: Application) -> laravel::Result<()> {
    app.command("roles:assign")
        .expects_confirmation("Create a new role?", false)
        .await
        .assert_successful()
        .assert_error_output_contains("No roles found.");

    assert!(Role::all_live().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn accepting_the_empty_assign_prompt_creates_a_role_and_assigns_it(app: Application) -> laravel::Result<()> {
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    let label = format!("{} - {}", user.email, user.id);

    app.command("roles:assign")
        .expects_confirmation("Create a new role?", true)
        .expects_question("Name of the role", "editor")
        .expects_question("Description of the role", "")
        .expects_confirmation("Create role `editor`?", true)
        .expects_question("Which user should receive this role?", &label)
        .expects_confirmation(
            format!("Assign role `editor` to user {} ({})?", user.email, user.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Role editor created successfully")
        .assert_error_output_contains("Assigned role `editor`");

    assert!(user.has_role("editor").await?);

    Ok(())
}

#[laravel::test]
async fn assigning_a_role_to_a_user_persists_membership(app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory().create().await?;

    app.command(&format!("roles:assign {} {}", role.id, user.id))
        .expects_confirmation(
            format!("Assign role `{}` to user {} ({})?", role.name, user.email, user.id),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Assigned role");

    assert!(user.has_role("editor").await?);

    Ok(())
}
