use app::models::{AccessToken, User};
use app::support::tokens;
use laravel::hash;
use laravel::testing::prelude::*;

use super::create_admin;

fn without_console() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_CONSOLE", "true")
        .create()
}

#[laravel::test]
async fn account_redirects_console_admins_to_console_profile(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let member = User::factory().create().await?;

    app.get("/account")
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/profile");

    app.get("/account")
        .acting_as(&member)
        .await
        .assert_ok()
        .assert_inertia()
        .component("account/Show");

    Ok(())
}

#[laravel::test(app = without_console)]
async fn account_renders_standalone_page_for_admins_when_console_is_disabled(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    app.get("/account")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("account/Show");

    app.get("/console/profile").acting_as(&admin).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn profile_requires_console_admin_access(app: Application) -> laravel::Result<()> {
    let member = User::factory().create().await?;

    app.get("/console/profile").await.assert_redirect_to("/login");
    app.get("/console/profile").acting_as(&member).await.assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn admin_views_profile_with_own_tokens_and_status(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let other = User::factory().create().await?;

    let long_lived = tokens::issue(&admin, "cli-main", Some(30 * 86_400)).await?;
    let expiring = tokens::issue(&admin, "short-lived", Some(3 * 86_400)).await?;
    let revoked = tokens::issue(&admin, "old-token", Some(30 * 86_400)).await?;
    tokens::revoke(revoked.record.id).await?;
    let _other_token = tokens::issue(&other, "other-user-token", Some(30 * 86_400)).await?;

    let page = app
        .get("/console/profile")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();

    assert_eq!(page.page().component, "console/profile/Show");
    page.equals("profile.email", admin.email.as_str())
        .equals("profile.name", admin.name.as_str())
        .equals("profile.hasPassword", true)
        .has_count("tokens", 2);

    let tokens_prop = page.page().props["tokens"]
        .as_array()
        .expect("tokens prop should be an array");
    let long_row = tokens_prop
        .iter()
        .find(|row| row["id"] == long_lived.record.id.to_string())
        .expect("long-lived token should be present");
    assert_eq!(long_row["status"], "active");

    let expiring_row = tokens_prop
        .iter()
        .find(|row| row["id"] == expiring.record.id.to_string())
        .expect("expiring token should be present");
    assert_eq!(expiring_row["status"], "expiring");

    Ok(())
}

#[laravel::test]
async fn admin_can_update_profile_and_password(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let existing = User::factory().create().await?;

    // Update name and email
    app.patch("/console/profile")
        .acting_as(&admin)
        .json(json!({
            "name": "Maya Lin",
            "email": "maya@example.com",
        }))
        .await
        .assert_redirect_to("/console/profile");

    let refreshed = User::query().filter(User::id.eq(admin.id)).first_or_fail().await?;
    assert_eq!(refreshed.name, "Maya Lin");
    assert_eq!(refreshed.email, "maya@example.com");

    // Duplicate email fails validation
    app.patch("/console/profile")
        .acting_as(&refreshed)
        .json(json!({
            "name": "Maya Lin",
            "email": existing.email,
        }))
        .await
        .assert_invalid(&["email"]);

    // Wrong current password fails validation
    app.put("/console/profile/password")
        .acting_as(&refreshed)
        .json(json!({
            "current_password": "wrong-password",
            "password": "new-secret-password",
        }))
        .await
        .assert_invalid(&["current_password"]);

    // Correct current password updates password hash
    app.put("/console/profile/password")
        .acting_as(&refreshed)
        .json(json!({
            "current_password": "password",
            "password": "new-secret-password",
        }))
        .await
        .assert_redirect_to("/console/profile");

    let updated = User::query().filter(User::id.eq(admin.id)).first_or_fail().await?;
    let hash_value = updated.password.as_ref().expect("user should still have a password");
    assert!(hash::check("new-secret-password", hash_value).await);

    Ok(())
}

#[laravel::test]
async fn admin_can_issue_and_revoke_own_personal_tokens_only(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let other = User::factory().create().await?;
    let other_token = tokens::issue(&other, "other-secret", Some(3600)).await?;

    // Issue personal token
    app.post("/console/profile/tokens")
        .acting_as(&admin)
        .json(json!({
            "name": "local-mcp-cli",
            "ttl_seconds": 86400,
        }))
        .await
        .assert_redirect_to("/console/profile");

    let created = AccessToken::query()
        .filter(AccessToken::user_id.eq(admin.id) & AccessToken::name.eq("local-mcp-cli"))
        .first_or_fail()
        .await?;
    assert!(created.is_live());

    // Cannot revoke another user's token through personal profile endpoint
    app.delete(format!("/console/profile/tokens/{}", other_token.record.id))
        .acting_as(&admin)
        .await
        .assert_not_found();

    // Can revoke own token
    app.delete(format!("/console/profile/tokens/{}", created.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/profile");

    let revoked = AccessToken::query()
        .filter(AccessToken::id.eq(created.id))
        .first_or_fail()
        .await?;
    assert!(revoked.revoked_at.is_some());

    Ok(())
}

#[laravel::test]
async fn changing_your_email_on_the_profile_page_clears_verification(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    app.patch("/console/profile")
        .acting_as(&admin)
        .json(json!({ "name": "Maya Lin", "email": "maya@example.com" }))
        .await
        .assert_redirect_to("/console/profile");

    let admin = User::find_or_fail(admin.id).await?;
    assert!(admin.email_verified_at.is_none());

    app.get("/console/profile")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("profile.emailVerified", false);

    Ok(())
}
