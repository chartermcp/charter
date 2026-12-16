use app::models::{Role, User};
use laravel::hash;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_user_via_prompts_persists_it_with_roles(app: Application) -> laravel::Result<()> {
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    Role::factory().state(|role, _| role.name("viewer")).create().await?;

    app.command("users:create")
        .expects_question("Name of the user", "Ada Lovelace")
        .expects_question("Email address", "Ada@Example.com")
        .expects_password("Password", "correct-horse")
        .expects_password("Confirm password", "correct-horse")
        .expects_multiselect("Roles", [editor.id])
        .expects_confirmation("Create user `ada@example.com`?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("User ada@example.com created successfully");

    let user = User::query()
        .filter(User::email.eq("ada@example.com"))
        .first_or_fail()
        .await?;

    assert_eq!(user.name, "Ada Lovelace");
    assert!(hash::check("correct-horse", user.password.as_ref().unwrap()).await);
    assert!(user.has_role("editor").await?);
    assert!(!user.has_role("viewer").await?);

    Ok(())
}

#[laravel::test]
async fn creating_a_user_with_no_roles_can_create_one_and_assign_it(app: Application) -> laravel::Result<()> {
    app.command("users:create")
        .expects_question("Name of the user", "Ada Lovelace")
        .expects_question("Email address", "ada@example.com")
        .expects_password("Password", "correct-horse")
        .expects_password("Confirm password", "correct-horse")
        .expects_confirmation("Create a new role?", true)
        .expects_question("Name of the role", "editor")
        .expects_question("Description of the role", "")
        .expects_confirmation("Create role `editor`?", true)
        .expects_confirmation("Create user `ada@example.com`?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Role editor created successfully")
        .assert_error_output_contains("User ada@example.com created successfully");

    let user = User::query()
        .filter(User::email.eq("ada@example.com"))
        .first_or_fail()
        .await?;

    assert!(user.has_role("editor").await?);

    Ok(())
}

#[laravel::test]
async fn creating_a_user_with_arguments_skips_those_prompts(app: Application) -> laravel::Result<()> {
    app.command("users:create 'Grace Hopper' grace@example.com")
        .expects_password("Password", "correct-horse")
        .expects_password("Confirm password", "correct-horse")
        .expects_confirmation("Create a new role?", false)
        .expects_confirmation("Create user `grace@example.com`?", true)
        .await
        .assert_successful();

    assert!(User::taken_emails(None).await?.contains("grace@example.com"));

    Ok(())
}

#[laravel::test]
async fn creating_a_user_with_a_taken_email_fails_regardless_of_case(app: Application) -> laravel::Result<()> {
    User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;

    app.command("users:create 'Ada Two' ADA@example.com")
        .await
        .assert_failed()
        .assert_error_output_contains("already taken");

    assert_eq!(User::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn creating_a_user_rejects_a_malformed_email(app: Application) -> laravel::Result<()> {
    app.command("users:create 'Ada' not-an-email")
        .await
        .assert_failed()
        .assert_error_output_contains("valid email");

    Ok(())
}

#[laravel::test]
async fn creating_a_user_rejects_a_blank_or_oversized_name(app: Application) -> laravel::Result<()> {
    app.command("users:create '   ' ada@example.com")
        .await
        .assert_failed()
        .assert_error_output_contains("Name cannot be empty");

    let name = "a".repeat(256);

    app.command(&format!("users:create {name} ada@example.com"))
        .await
        .assert_failed()
        .assert_error_output_contains("255 characters");

    assert_eq!(User::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn declining_the_confirmation_creates_nothing(app: Application) -> laravel::Result<()> {
    app.command("users:create Ada ada@example.com")
        .expects_password("Password", "correct-horse")
        .expects_password("Confirm password", "correct-horse")
        .expects_confirmation("Create a new role?", false)
        .expects_confirmation("Create user `ada@example.com`?", false)
        .await
        .assert_successful();

    assert_eq!(User::query().count().await?, 0);

    Ok(())
}
