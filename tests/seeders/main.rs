use app::models::{
    AccessToken, AssistantRun, AssistantRunStatus, AssistantToolCall, Field, LedgerEntry, Permission, Resource, Role,
    User,
};
use app::seeders;
use app::support::authz::{Action, grants_all_fields, resolve_for_user};
use app::support::registry::Registry;
use app::support::sensitive::{self, MASK};
use laravel::hash;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;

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

    let phone = Field::find_live_by_name_or_fail("phone").await?;
    assert!(phone.sensitive);
    let email = Field::find_live_by_name_or_fail("email").await?;
    assert!(!email.sensitive);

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
        for name in identifying_fields(&resource.name) {
            let field = bound
                .iter()
                .find(|field| field.model.name == *name)
                .unwrap_or_else(|| panic!("{} is missing identifying field {name}", resource.name));
            assert!(field.join.searchable, "{}.{name} should be searchable", resource.name);
        }
    }

    assert_phone_binding().await?;

    Ok(())
}

fn identifying_fields(resource: &str) -> &'static [&'static str] {
    match resource {
        "articles" => &["title"],
        "products" => &["name", "sku"],
        "customers" => &["full_name", "email"],
        "tickets" => &["subject"],
        "orders" => &["notes", "reference"],
        other => panic!("unexpected resource {other}"),
    }
}

async fn connection_has_table(name: &str) -> laravel::Result<bool> {
    laravel::db::default_connection()?.schema().has_table(name).await
}

#[laravel::test]
async fn the_users_seeder_creates_the_directory_with_the_shared_password(app: Application) -> laravel::Result<()> {
    app.seed(seeders::users).await;
    seeders::users().await?;

    assert_eq!(User::query().count().await?, 182);
    assert_eq!(
        User::query()
            .filter(User::email_verified_at.is_not_null())
            .count()
            .await?,
        152
    );

    let admin = User::query()
        .filter(User::email.eq("alex@chartermcp.com"))
        .first_or_fail()
        .await?;
    let password = admin
        .password
        .as_ref()
        .ok_or_else(|| laravel::Error::msg("seeded admin is missing a password"))?;
    assert!(hash::check("password123", password).await);

    let other = User::query()
        .filter(User::email.ne("alex@chartermcp.com"))
        .first_or_fail()
        .await?;
    let other_password = other
        .password
        .as_ref()
        .ok_or_else(|| laravel::Error::msg("seeded user is missing a password"))?;
    assert!(hash::check("password123", other_password).await);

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

    let articles = Resource::find_live_by_name_or_fail("articles").await?;
    let permission = Permission::find_for(admin.id, articles.id, Action::Read)
        .await?
        .unwrap();
    let fields = permission.field_names().unwrap();
    assert!(grants_all_fields(&fields));
    assert!(permission.filters.is_none());

    assert_admin_reads_customer_phone().await?;
    assert_customer_permissions_skip_phone().await?;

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
        let expected = record_count(&resource.name);
        assert_eq!(count, expected, "{} has {count} records", resource.name);
        assert_recent(resource.name.as_str(), "created_at").await?;
    }

    assert_number_fields().await?;
    assert_encrypted_customer_phones().await?;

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

#[laravel::test]
async fn the_database_seeder_fills_the_console_with_a_ninety_day_history(app: Application) -> laravel::Result<()> {
    app.seed(seeders::database).await;

    let mut records = 0;
    for resource in Resource::all_live().await? {
        records += laravel::db::table(resource.name.as_str()).count().await?;
    }
    assert_eq!(records, 3_642);

    assert_eq!(User::query().count().await?, 182);
    assert_eq!(
        User::query()
            .filter(User::email_verified_at.is_not_null())
            .count()
            .await?,
        152
    );

    let admin = User::query()
        .filter(User::email.eq("alex@chartermcp.com"))
        .first_or_fail()
        .await?;
    assert!(admin.has_role("admin").await?);
    assert_eq!(
        AccessToken::query()
            .filter(AccessToken::user_id.eq(admin.id) & AccessToken::revoked_at.is_null())
            .count()
            .await?,
        3
    );

    let now = laravel::now().timestamp();
    let soon = now.plus(7.days());
    assert_eq!(AccessToken::query().count().await?, 14);
    assert_eq!(
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now))
            .count()
            .await?,
        9
    );
    assert_eq!(
        AccessToken::query()
            .filter(
                AccessToken::revoked_at.is_null() & AccessToken::expires_at.gt(now) & AccessToken::expires_at.le(soon)
            )
            .count()
            .await?,
        2
    );
    assert_eq!(
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_not_null())
            .count()
            .await?,
        3
    );
    assert_eq!(
        AccessToken::query()
            .filter(AccessToken::revoked_at.is_null() & AccessToken::expires_at.le(now))
            .count()
            .await?,
        2
    );

    assert_eq!(LedgerEntry::query().count().await?, 303);
    assert_seeded_ledger_objects().await?;
    assert_seeded_assistant_metrics().await?;
    assert_recent("users", "created_at").await?;
    assert_recent("_tokens", "created_at").await?;
    assert_recent("_ledger_entries", "occurred_at").await?;
    assert_recent("_assistant_runs", "created_at").await?;
    assert_recent("_assistant_tool_calls", "created_at").await?;
    assert_number_fields().await?;
    assert_encrypted_customer_phones().await?;
    assert_admin_reads_customer_phone().await?;

    let showcase = laravel::db::default_connection()?
        .query("SELECT count(*) AS n FROM products WHERE data->>'sku' = 'ELC-1080'")
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);
    assert_eq!(showcase, 1, "the showcase product ELC-1080 should be seeded");

    Ok(())
}

fn record_count(name: &str) -> u64 {
    match name {
        "articles" => 624,
        "products" => 501,
        "customers" => 705,
        "orders" => 972,
        "tickets" => 840,
        other => panic!("unexpected resource {other}"),
    }
}

async fn assert_seeded_assistant_metrics() -> laravel::Result<()> {
    assert_eq!(AssistantRun::query().count().await?, 48);
    assert!(AssistantToolCall::query().count().await? > 0);

    assert!(
        AssistantRun::query()
            .filter(AssistantRun::user_id.is_null())
            .count()
            .await?
            > 0,
        "terminal Assistant runs should be seeded"
    );
    assert!(
        AssistantRun::query()
            .filter(AssistantRun::user_id.is_not_null())
            .count()
            .await?
            > 0,
        "console Assistant runs should be seeded"
    );
    assert!(
        AssistantRun::query()
            .filter(AssistantRun::status.eq(AssistantRunStatus::Failed))
            .count()
            .await?
            > 0,
        "failed Assistant runs should be seeded"
    );

    let conversations = laravel::db::default_connection()?
        .query("SELECT count(DISTINCT conversation_id) AS n FROM _assistant_runs WHERE conversation_id IS NOT NULL")
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);
    assert_eq!(conversations, 32);

    let multi_run = laravel::db::default_connection()?
        .query(
            "SELECT count(*) AS n FROM (\
             SELECT conversation_id FROM _assistant_runs \
             WHERE conversation_id IS NOT NULL \
             GROUP BY conversation_id HAVING count(*) > 1\
             ) conversations",
        )
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);
    assert!(
        multi_run > 0,
        "some Assistant conversations should have more than one run"
    );

    let deleted = laravel::db::default_connection()?
        .query(
            "SELECT count(*) AS n FROM _assistant_runs r \
             WHERE r.conversation_id IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM agent_conversations c WHERE c.id = r.conversation_id)",
        )
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);
    assert_eq!(
        deleted, 48,
        "seeded Assistant metrics should outlive deleted conversations"
    );

    let since = |seconds: i64| laravel::now().minus(seconds.seconds()).timestamp();
    for (label, window) in [
        ("24h", 24 * 3600),
        ("7d", 7 * 24 * 3600),
        ("30d", 30 * 24 * 3600),
        ("90d", 90 * 24 * 3600),
    ] {
        let count = AssistantRun::query()
            .filter(AssistantRun::created_at.ge(since(window)))
            .count()
            .await?;
        assert!(count > 0, "Assistant metrics should have runs in the last {label}");
    }

    let tools = laravel::db::default_connection()?
        .query("SELECT count(DISTINCT tool) AS n FROM _assistant_tool_calls")
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);
    assert_eq!(tools, 4, "seeded Assistant tool calls should use each read tool");

    Ok(())
}

async fn assert_seeded_ledger_objects() -> laravel::Result<()> {
    let labeled_as_actor = laravel::db::default_connection()?
        .query(
            "SELECT count(*) AS n FROM _ledger_entries \
             WHERE object->>'label' = subject->>'email'",
        )
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);

    assert_eq!(
        labeled_as_actor, 0,
        "seeded ledger objects should name the field, resource, or record they describe"
    );

    Ok(())
}

async fn assert_recent(table: &str, column: &str) -> laravel::Result<()> {
    let sql = format!(
        "SELECT count(*) AS n FROM \"{}\" WHERE \"{column}\" > now() OR \"{column}\" < now() - interval '90 days'",
        table.replace('"', "")
    );
    let outside = laravel::db::default_connection()?
        .query(laravel::db::AssertSqlSafe(sql))
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);

    assert_eq!(outside, 0, "{table}.{column} has timestamps outside the last 90 days");

    Ok(())
}

async fn assert_number_fields() -> laravel::Result<()> {
    for (table, field) in [
        ("articles", "view_count"),
        ("products", "price"),
        ("products", "stock"),
        ("orders", "total"),
        ("orders", "discount_percent"),
        ("tickets", "estimate_hours"),
    ] {
        let sql = format!(
            "SELECT count(*) AS n FROM \"{table}\" \
             WHERE data ? '{field}' AND jsonb_typeof(data->'{field}') <> 'number'"
        );
        let strings = laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .select_one_as::<CountRow>()
            .await?
            .map(|row| row.n)
            .unwrap_or(0);

        assert_eq!(strings, 0, "{table}.{field} should be stored as a JSON number");
    }

    let metadata = laravel::db::default_connection()?
        .query(
            "SELECT count(*) AS n FROM products \
             WHERE data ? 'metadata' AND jsonb_typeof(data->'metadata'->'weight_kg') <> 'number'",
        )
        .select_one_as::<CountRow>()
        .await?
        .map(|row| row.n)
        .unwrap_or(0);
    assert_eq!(metadata, 0, "product metadata.weight_kg should be a JSON number");

    Ok(())
}

#[derive(laravel::db::FromRow)]
struct CountRow {
    n: i64,
}

fn is_system_column(name: &str) -> bool {
    matches!(name, "id" | "created_at" | "updated_at")
}

async fn assert_phone_binding() -> laravel::Result<()> {
    let customers = Resource::find_live_by_name_or_fail("customers").await?;
    let bound = customers.fields().joined().get().await?;
    let phone = bound
        .iter()
        .find(|field| field.model.name == "phone")
        .expect("customers.phone should be bound");

    assert!(phone.model.sensitive);
    assert!(!phone.join.unique, "customers.phone should not be unique");
    assert!(!phone.join.searchable, "customers.phone should not be searchable");
    assert!(!phone.join.sortable, "customers.phone should not be sortable");
    assert!(
        phone.join.generated_from.is_none(),
        "customers.phone should not be generated"
    );

    Ok(())
}

async fn assert_encrypted_customer_phones() -> laravel::Result<()> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resource = snapshot
        .resource("customers")
        .ok_or_else(|| laravel::Error::msg("customers was not seeded"))?;
    let rows = laravel::db::table("customers").pluck::<Value>("data").await?;
    let mut stored_phones = 0;

    for mut data in rows {
        let attributes = data
            .as_object_mut()
            .ok_or_else(|| laravel::Error::msg("customer data is not an object"))?;

        if let Some(email) = attributes.get("email") {
            let email = email.as_str().expect("email stays plaintext");
            assert!(email.contains('@'), "email should stay plaintext, got {email}");
        }

        match attributes.get("phone") {
            None => continue,
            Some(stored) if stored.is_null() => continue,
            Some(stored) => {
                let ciphertext = stored.as_str().expect("phone is stored as ciphertext");
                assert_ne!(ciphertext, MASK);
                assert!(
                    !ciphertext.starts_with("+1 "),
                    "customer phone should be ciphertext, got {ciphertext}"
                );
            }
        }
        stored_phones += 1;

        sensitive::decrypt_attributes(&resource, attributes)?;
        let plaintext = attributes
            .get("phone")
            .and_then(Value::as_str)
            .expect("decrypted phone");
        assert!(
            plaintext.starts_with("+1 555"),
            "decrypted phone should be the seeded sample, got {plaintext}"
        );
    }

    assert!(stored_phones > 0, "no customer phones were seeded");

    Ok(())
}

async fn assert_admin_reads_customer_phone() -> laravel::Result<()> {
    let customers = Resource::find_live_by_name_or_fail("customers").await?;
    let admin = Role::find_live_by_name("admin")
        .await?
        .ok_or_else(|| laravel::Error::msg("admin role was not seeded"))?;
    let permission = Permission::find_for(admin.id, customers.id, Action::Read)
        .await?
        .ok_or_else(|| laravel::Error::msg("admin cannot read customers"))?;
    let fields = permission
        .field_names()
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    assert!(
        grants_all_fields(&fields) || fields.iter().any(|name| name == "phone"),
        "admin should read customers.phone"
    );

    Ok(())
}

async fn assert_customer_permissions_skip_phone() -> laravel::Result<()> {
    let customers = Resource::find_live_by_name_or_fail("customers").await?;

    for permission in Permission::query()
        .filter(Permission::resource_id.eq(customers.id))
        .get()
        .await?
    {
        if let Some(filters) = &permission.filters {
            assert!(
                !filters.to_string().contains("\"phone\""),
                "permission filters cannot name sensitive field phone"
            );
        }
        if let Some(checks) = &permission.checks {
            assert!(
                !checks.to_string().contains("\"phone\""),
                "permission checks cannot name sensitive field phone"
            );
        }
    }

    Ok(())
}
