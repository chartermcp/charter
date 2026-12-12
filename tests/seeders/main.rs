use app::models::{Field, Permission, Resource, Role};
use app::seeders;
use app::support::authz::Action;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_roles_seeder_creates_each_role_once(app: Application) -> laravel::Result<()> {
    app.seed(seeders::roles).await;
    seeders::roles().await?;

    let names = Role::all_live()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect::<Vec<_>>();

    assert_eq!(names, ["admin", "editor", "user", "viewer"]);

    Ok(())
}

#[laravel::test]
async fn the_fields_seeder_creates_each_field_once(app: Application) -> laravel::Result<()> {
    app.seed(seeders::fields).await;
    seeders::fields().await?;

    assert_eq!(Field::all_live().await?.len(), 6);

    let status = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(status.field_type, "enum");
    assert!(status.enum_values.is_some());

    let author = Field::find_live_by_name_or_fail("author_id").await?;
    assert_eq!(author.field_type, "relation");
    assert!(author.relations.is_some());

    Ok(())
}

#[laravel::test]
async fn the_permissions_seeder_grants_each_role_its_actions(app: Application) -> laravel::Result<()> {
    app.seed(seeders::permissions).await;

    let resources = Resource::all_live().await?;
    assert!(resources.iter().any(|resource| resource.read_only));
    assert!(resources.iter().any(|resource| !resource.read_only));

    let admin = Role::find_live_by_name("admin").await?.unwrap();
    let editor = Role::find_live_by_name("editor").await?.unwrap();
    let viewer = Role::find_live_by_name("viewer").await?.unwrap();

    for resource in &resources {
        let writable = !resource.read_only;

        assert!(viewer.has_permission_to(resource.id, Action::Read).await?);
        assert!(!viewer.has_permission_to(resource.id, Action::Create).await?);

        assert_eq!(editor.has_permission_to(resource.id, Action::Update).await?, writable);
        assert!(!editor.has_permission_to(resource.id, Action::Delete).await?);

        assert_eq!(admin.has_permission_to(resource.id, Action::Delete).await?, writable);
    }

    let permission = Permission::find_for(admin.id, resources[0].id, Action::Read)
        .await?
        .unwrap();
    let fields = permission.field_names().unwrap();
    assert_eq!(fields.first().map(String::as_str), Some("id"));
    assert!(fields.contains(&"title".to_string()));

    Ok(())
}
