use app::actions::resources::{self, NewResource};
use app::models::{Permission, Role};
use app::support::authz::Action;
use laravel::testing::prelude::*;

use super::create_admin;

#[laravel::test]
async fn admin_can_manage_roles_and_permissions_from_console(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let resource = resources::create(NewResource {
        name: String::from("guides"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    // Create role
    app.post("/console/roles")
        .acting_as(&admin)
        .json(json!({
            "name": "editor",
            "description": "Content editors",
        }))
        .await
        .assert_redirect_to("/console/permissions?role=editor");

    let editor = Role::find_live_by_name("editor").await?.expect("editor role");

    // Grant permission with row filter
    app.post("/console/permissions")
        .acting_as(&admin)
        .json(json!({
            "role_id": editor.id,
            "resource_id": resource.id,
            "action": "read",
            "all_fields": true,
            "fields": [],
            "filters_json": "[{\"field\":\"status\",\"operator\":\"eq\",\"value\":\"published\"}]",
        }))
        .await
        .assert_redirect_to("/console/permissions?role=editor");

    let permission = Permission::find_for(editor.id, resource.id, Action::Read)
        .await?
        .expect("permission granted");
    assert!(permission.filters.is_some());

    // Update permission
    app.patch(format!("/console/permissions/{}", permission.id))
        .acting_as(&admin)
        .json(json!({
            "all_fields": false,
            "fields": ["title"],
            "filters_json": "",
            "checks_json": "",
            "description": "Titles only",
        }))
        .await
        .assert_redirect_to("/console/permissions?role=editor");

    let updated = Permission::find_for(editor.id, resource.id, Action::Read)
        .await?
        .expect("updated permission");
    assert_eq!(updated.description.as_deref(), Some("Titles only"));

    // View permissions matrix
    let page = app
        .get("/console/permissions?role=editor")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(page.page().component, "console/permissions/Index");
    page.equals("selectedRole", "editor");

    // Revoke permission
    app.delete(format!("/console/permissions/{}", permission.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/permissions?role=editor");

    assert!(
        Permission::find_for(editor.id, resource.id, Action::Read)
            .await?
            .is_none()
    );

    Ok(())
}
