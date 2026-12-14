use app::models::{Field, Permission, Resource, Role, User};
use app::seeders;
use app::support::authz::{Action, grants_all_fields, resolve_for_user};
use laravel::model::create;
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

    assert_eq!(Field::all_live().await?.len(), 40);

    let status = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(status.field_type, "enum");
    assert!(status.enum_values.is_some());

    let author = Field::find_live_by_name_or_fail("author_id").await?;
    assert_eq!(author.field_type, "relation");
    assert!(author.relations.is_some());

    Ok(())
}

#[laravel::test]
async fn the_resources_seeder_binds_eight_fields_with_valid_rules_to_each_resource(
    app: Application,
) -> laravel::Result<()> {
    app.seed(seeders::resources).await;
    seeders::resources().await?;

    let resources = Resource::all_live().await?;
    assert_eq!(resources.len(), 5);

    for resource in &resources {
        let bound = resource.fields().joined().get().await?;
        assert_eq!(bound.len(), 8, "{} should have eight fields", resource.name);
        assert!(
            connection_has_table(&resource.name).await?,
            "{} should have a table",
            resource.name
        );
    }

    Ok(())
}

async fn connection_has_table(name: &str) -> laravel::Result<bool> {
    laravel::db::default_connection()?.schema().has_table(name).await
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

    let articles = Resource::find_live_by_name_or_fail("articles").await?;
    let permission = Permission::find_for(admin.id, articles.id, Action::Read)
        .await?
        .unwrap();
    let fields = permission.field_names().unwrap();
    assert!(grants_all_fields(&fields));
    assert!(permission.filters.is_none());

    let viewer_read = Permission::find_for(viewer.id, articles.id, Action::Read)
        .await?
        .unwrap();
    assert!(viewer_read.filters.is_some());

    let editor_create = Permission::find_for(editor.id, articles.id, Action::Create)
        .await?
        .unwrap();
    assert!(editor_create.checks.is_some());

    Ok(())
}

#[laravel::test]
async fn the_records_seeder_fills_each_resource_with_owned_and_orphaned_records(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() {
        email: "test@example.com",
    })
    .await?;

    app.seed(seeders::records).await;

    for resource in Resource::all_live().await? {
        let count = laravel::db::table(resource.name.as_str()).count().await?;
        assert!((20..=30).contains(&count), "{} has {count} records", resource.name);
    }

    let owner = user.id.to_string();
    let authors = laravel::db::table("articles")
        .pluck::<serde_json::Value>("data")
        .await?
        .into_iter()
        .filter_map(|data| data["author_id"].as_str().map(str::to_string))
        .collect::<Vec<_>>();

    assert!(authors.contains(&owner), "no article belongs to the test user");
    assert!(
        authors.iter().any(|author| *author != owner),
        "every article belongs to the test user"
    );

    let customers = laravel::db::table("customers").pluck::<String>("id").await?;
    let orders = laravel::db::table("orders").pluck::<serde_json::Value>("data").await?;

    for data in orders {
        if let Some(customer) = data["customer_id"].as_str() {
            assert!(customers.iter().any(|id| id == customer));
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_test_user_reads_every_resource_with_all_fields_on_some_and_a_subset_on_others(
    app: Application,
) -> laravel::Result<()> {
    app.seed(seeders::database).await;

    let user = User::query()
        .filter(User::email.eq("test@example.com"))
        .first_or_fail()
        .await?;
    let (mut all, mut some) = (0, 0);

    for resource in Resource::all_live().await? {
        let permission = resolve_for_user(&user, resource.id, Action::Read)
            .await?
            .unwrap_or_else(|| panic!("the test user cannot read {}", resource.name));

        let bound = resource.fields().joined().get().await?.len();
        let readable = permission.fields.iter().filter(|name| !is_system_column(name)).count();

        if readable == bound {
            all += 1;
        } else {
            some += 1;
            assert!(readable < bound);
        }
    }

    assert!(all > 0, "the test user reads a subset of every resource");
    assert!(some > 0, "the test user reads every field of every resource");

    Ok(())
}

fn is_system_column(name: &str) -> bool {
    matches!(name, "id" | "created_at" | "updated_at")
}
