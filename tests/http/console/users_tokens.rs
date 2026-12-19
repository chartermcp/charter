use app::models::{AccessToken, Role, User};
use laravel::testing::prelude::*;

use super::create_admin;

#[laravel::test]
async fn admin_can_manage_users_bulk_actions_and_tokens(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let writer_role = Role::factory().state(|role, _| role.name("writer")).create().await?;

    // Create user
    app.post("/console/users")
        .acting_as(&admin)
        .json(json!({
            "name": "Grace Hopper",
            "email": "grace@example.com",
            "password": "password123",
            "role_ids": [],
        }))
        .await
        .assert_redirect_to("/console/users");

    let grace = User::query()
        .filter(User::email.eq("grace@example.com"))
        .first_or_fail()
        .await?;

    // Bulk assign role
    app.post("/console/users/bulk")
        .acting_as(&admin)
        .json(json!({
            "action": "assign_role",
            "user_ids": [grace.id],
            "role_id": writer_role.id,
        }))
        .await
        .assert_redirect_to("/console/users");

    assert!(grace.has_role("writer").await?);

    // Issue token for Grace
    app.post("/console/tokens")
        .acting_as(&admin)
        .json(json!({
            "user_id": grace.id,
            "name": "grace-cli",
            "ttl_seconds": 3600,
        }))
        .await
        .assert_redirect_to("/console/tokens");

    let token = AccessToken::query()
        .filter(AccessToken::user_id.eq(grace.id))
        .first_or_fail()
        .await?;
    assert!(token.is_live());

    // View tokens page
    let tokens_page = app
        .get("/console/tokens")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(tokens_page.page().component, "console/tokens/Index");
    tokens_page.has_count("tokens", 1);

    // Bulk revoke tokens for Grace
    app.post("/console/users/bulk")
        .acting_as(&admin)
        .json(json!({
            "action": "revoke_tokens",
            "user_ids": [grace.id],
        }))
        .await
        .assert_redirect_to("/console/users");

    let revoked = AccessToken::query()
        .filter(AccessToken::id.eq(token.id))
        .first_or_fail()
        .await?;
    assert!(!revoked.is_live());

    // View users page
    let users_page = app
        .get("/console/users")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(users_page.page().component, "console/users/Index");

    Ok(())
}
