use app::events::{FieldCreated, ResourceCreated, ResourceDeleted};
use app::models::{Field, Permission, Resource, Role};
use app::support::authz::Action;
use laravel::event;
use laravel::testing::prelude::*;
use serde_json::json;

use super::{SAMPLE, TempConfig};

#[laravel::test]
async fn a_dry_run_lists_the_changes_and_writes_nothing(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let config = TempConfig::with(SAMPLE);

    app.command(&config.import(""))
        .await
        .assert_successful()
        .assert_output_contains("posts")
        .assert_output_contains("title")
        .assert_output_contains("create")
        .assert_error_output_contains("Dry run");

    app.assert_database_count("_resources", 0).await;
    app.assert_database_count("_fields", 0).await;
    app.assert_database_count("_roles", 0).await;
    app.assert_database_count("_permissions", 0).await;
    events.assert_nothing_dispatched();

    Ok(())
}

#[laravel::test]
async fn applying_creates_the_registry_and_dispatches_events(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let config = TempConfig::with(SAMPLE);

    app.command(&config.import("--apply"))
        .await
        .assert_successful()
        .assert_error_output_contains("Imported");

    let resource = Resource::find_live_by_name_or_fail("posts").await?;
    assert_eq!(resource.description.as_deref(), Some("Blog posts"));
    assert!(resource.enabled);

    let status = Field::find_live_by_name_or_fail("status").await?;
    assert_eq!(status.field_type, "enum");
    assert_eq!(status.enum_values, Some(json!(["draft", "published"])));

    let author = Field::find_live_by_name_or_fail("author_id").await?;
    assert_eq!(
        author.relations,
        Some(json!({ "resource": "auth_users", "type": "many-to-one", "name": "author" }))
    );

    let title = Field::find_live_by_name_or_fail("title").await?;
    let binding = resource.fields().joined().find_or_fail(title.id).await?;
    assert!(binding.join.required);
    assert!(binding.join.sortable);
    assert_eq!(binding.join.validations, Some(json!({ "max_length": 200 })));

    let bound_status = resource.fields().joined().find_or_fail(status.id).await?;
    assert_eq!(bound_status.join.default_value, Some(json!("draft")));

    let role = Role::find_live_by_name("user").await?.expect("role should be created");
    let permission = Permission::find_for(role.id, resource.id, Action::Read)
        .await?
        .expect("permission should be created");
    assert_eq!(permission.field_names().unwrap(), ["id", "title", "author_id"]);
    assert_eq!(
        permission.filters,
        Some(json!([{ "field": "author_id", "operator": "eq", "claim": "id" }]))
    );

    events.assert_dispatched_times::<FieldCreated>(3);
    events.assert_dispatched_where::<ResourceCreated>(|event| event.resource.name == "posts");

    Ok(())
}

#[laravel::test]
async fn applying_the_same_file_twice_changes_nothing(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let config = TempConfig::with(SAMPLE);

    app.command(&config.import("--apply")).await.assert_successful();
    app.command(&config.import("--apply"))
        .await
        .assert_successful()
        .assert_output_contains("No changes");

    events.assert_dispatched_times::<ResourceCreated>(1);
    app.assert_database_count("_permissions", 1).await;

    Ok(())
}

#[laravel::test]
async fn applying_updates_rows_that_changed(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let config = TempConfig::with(SAMPLE);
    app.command(&config.import("--apply")).await.assert_successful();

    let changed = SAMPLE
        .replace("Blog posts", "All posts")
        .replace("required = true, sortable", "required = false, sortable")
        .replace(
            r#"fields = ["id", "title", "author_id"]"#,
            r#"fields = ["id", "title"]"#,
        );
    config.write(&changed);

    app.command(&config.import("--apply"))
        .await
        .assert_successful()
        .assert_output_contains("update");

    let resource = Resource::find_live_by_name_or_fail("posts").await?;
    assert_eq!(resource.description.as_deref(), Some("All posts"));

    let title = Field::find_live_by_name_or_fail("title").await?;
    assert!(!resource.fields().joined().find_or_fail(title.id).await?.join.required);

    let role = Role::find_live_by_name("user").await?.unwrap();
    let permission = Permission::find_for(role.id, resource.id, Action::Read).await?.unwrap();
    assert_eq!(permission.field_names().unwrap(), ["id", "title"]);

    Ok(())
}

#[laravel::test]
async fn rows_missing_from_the_file_stay_unless_pruned(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let both = format!("{SAMPLE}\n[[resources]]\nname = \"pages\"\n");
    let config = TempConfig::with(&both);
    app.command(&config.import("--apply")).await.assert_successful();

    config.write(SAMPLE);

    app.command(&config.import("--apply")).await.assert_successful();
    assert!(Resource::find_live_by_name_or_fail("pages").await.is_ok());

    app.command(&config.import("--apply --prune"))
        .await
        .assert_failed()
        .assert_error_output_contains("--yes");
    assert!(Resource::find_live_by_name_or_fail("pages").await.is_ok());

    app.command(&config.import("--prune"))
        .await
        .assert_successful()
        .assert_output_contains("pages")
        .assert_output_contains("delete");
    assert!(Resource::find_live_by_name_or_fail("pages").await.is_ok());

    app.command(&config.import("--apply --prune --yes"))
        .await
        .assert_successful();
    assert!(Resource::find_live_by_name_or_fail("pages").await.is_err());
    assert!(Resource::find_live_by_name_or_fail("posts").await.is_ok());

    events.assert_dispatched_times::<ResourceDeleted>(1);
    events.assert_dispatched_where::<ResourceDeleted>(|event| event.resource.name == "pages");

    Ok(())
}

#[laravel::test]
async fn pruning_removes_fields_bindings_and_permissions_missing_from_the_file(
    app: Application,
) -> laravel::Result<()> {
    let _events = event::fake();
    let config = TempConfig::with(SAMPLE);
    app.command(&config.import("--apply")).await.assert_successful();

    let pruned = r#"
[[fields]]
name = "title"
type = "string"

[[resources]]
name = "posts"
fields = [{ field = "title" }]
"#;
    config.write(pruned);

    app.command(&config.import("--apply --prune --yes"))
        .await
        .assert_successful();

    assert!(Field::find_live_by_name_or_fail("status").await.is_err());
    assert!(Field::find_live_by_name_or_fail("author_id").await.is_err());
    app.assert_database_count("_permissions", 0).await;

    let resource = Resource::find_live_by_name_or_fail("posts").await?;
    assert_eq!(resource.fields().get().await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn the_webhooks_section_is_imported(app: Application) -> laravel::Result<()> {
    let _events = event::fake();
    let config = TempConfig::with(&format!(
        "{SAMPLE}\n[[webhooks]]\nname = \"notify\"\nurl = \"https://example.com/hooks\"\nevents = [\"record.*\"]\nheaders = [{{ name = \"Authorization\", valueEnv = \"CHARTER_WEBHOOK_NOTIFY_AUTH\" }}]\n"
    ));

    app.command(&config.import("--apply")).await.assert_successful();

    let webhook = app::models::Webhook::find_live_by_name_or_fail("notify").await?;
    assert_eq!(webhook.url, "https://example.com/hooks");
    assert_eq!(webhook.header_list()[0].value_env, "CHARTER_WEBHOOK_NOTIFY_AUTH");

    let export = app::actions::config::export().await?;
    assert!(export.contains("CHARTER_WEBHOOK_NOTIFY_AUTH"));
    assert!(!export.contains("testing-webhook-secret"));

    Ok(())
}

#[laravel::test]
async fn invalid_files_are_rejected_without_writing(app: Application) -> laravel::Result<()> {
    let cases = [
        (
            "a declared auth_users resource",
            "[[resources]]\nname = \"auth_users\"\n",
            "reserved",
        ),
        (
            "an unknown filter operator",
            "[[resources]]\nname = \"posts\"\n\n[[permissions]]\nresourceName = \"posts\"\nrole = \"user\"\naction = \"read\"\nfields = [\"id\"]\nfilters = [{ field = \"id\", operator = \"like\", value = \"x\" }]\n",
            "like",
        ),
        (
            "a permission for an unknown resource",
            "[[permissions]]\nresourceName = \"ghosts\"\nrole = \"user\"\naction = \"read\"\nfields = [\"id\"]\n",
            "unknown resource `ghosts`",
        ),
        (
            "a binding to an unknown field",
            "[[resources]]\nname = \"posts\"\nfields = [{ field = \"missing\" }]\n",
            "unknown field `missing`",
        ),
        (
            "an enum without values",
            "[[fields]]\nname = \"status\"\ntype = \"enum\"\n",
            "enumValues",
        ),
        (
            "a relation to an unknown resource",
            "[[fields]]\nname = \"owner\"\ntype = \"relation\"\nrelations = { resource = \"ghosts\", type = \"many-to-one\" }\n",
            "unknown resource `ghosts`",
        ),
        (
            "an enum one_of value outside enumValues",
            "[[fields]]\nname = \"status\"\ntype = \"enum\"\nenumValues = [\"draft\"]\n\n[[resources]]\nname = \"posts\"\nfields = [{ field = \"status\", validations = { one_of = [\"live\"] } }]\n",
            "not in `enumValues`",
        ),
        (
            "an unsupported field type",
            "[[fields]]\nname = \"title\"\ntype = \"varchar\"\n",
            "invalid type `varchar`",
        ),
        (
            "a rule that does not apply to the field type",
            "[[fields]]\nname = \"title\"\ntype = \"string\"\n\n[[resources]]\nname = \"posts\"\nfields = [{ field = \"title\", validations = { min_value = 1 } }]\n",
            "min_value",
        ),
        (
            "an unknown key",
            "[[resources]]\nname = \"posts\"\nbogus = true\n",
            "bogus",
        ),
        ("unparseable TOML", "[[resources\n", "could not parse"),
    ];

    for (label, contents, expected) in cases {
        println!("case: {label}");
        let events = event::fake();
        let config = TempConfig::with(contents);

        app.command(&config.import("--apply"))
            .await
            .assert_failed()
            .assert_error_output_contains(expected);

        app.assert_database_count("_resources", 0).await;
        app.assert_database_count("_fields", 0).await;
        app.assert_database_count("_permissions", 0).await;
        events.assert_nothing_dispatched();
    }

    Ok(())
}

#[laravel::test]
async fn a_missing_file_or_a_yaml_path_fails(app: Application) -> laravel::Result<()> {
    let config = TempConfig::missing();

    app.command(&config.import(""))
        .await
        .assert_failed()
        .assert_error_output_contains("could not read");

    app.command("config:import --path charter.yaml")
        .await
        .assert_failed()
        .assert_error_output_contains("TOML");

    Ok(())
}
