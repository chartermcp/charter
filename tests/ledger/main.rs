mod filters;
mod record_actions;
mod records;

use app::models::{Field, LedgerEntry, Permission, Resource, Role, User};
use app::support::authz::Action;
use app::support::ledger::{self, Link, Source};
use laravel::db;
use laravel::model::update;
use laravel::testing::prelude::*;
use serde_json::json;

async fn entries(action: &str) -> laravel::Result<Vec<LedgerEntry>> {
    LedgerEntry::query().filter(LedgerEntry::action.eq(action)).get().await
}

async fn only_entry(action: &str) -> laravel::Result<LedgerEntry> {
    let mut entries = entries(action).await?;

    assert_eq!(entries.len(), 1, "expected exactly one `{action}` entry");

    Ok(entries.remove(0))
}

#[laravel::test]
async fn creating_a_model_records_what_was_created(_app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;

    let entry = only_entry("role.created").await?;

    assert_eq!(
        entry.object,
        Some(json!({ "type": "role", "id": role.id.to_string(), "label": "editor" }))
    );
    assert_eq!(entry.scope, Some(json!({ "role_id": role.id.to_string() })));
    assert_eq!(entry.data["attributes"]["name"], "editor");
    assert_eq!(entry.subject, None);
    assert_eq!(entry.context["source"], "cli");
    assert_eq!(entry.actor_label(), "system");

    Ok(())
}

#[laravel::test]
async fn updating_a_model_records_old_and_new_values(_app: Application) -> laravel::Result<()> {
    let mut role = Role::factory().state(|role, _| role.name("editor")).create().await?;

    update!(role {
        description: Some("Writes things".to_string())
    })
    .await?;

    let entry = only_entry("role.updated").await?;

    assert_eq!(
        entry.data["changes"]["description"],
        json!({ "old": null, "new": "Writes things" })
    );
    assert!(entry.data["changes"].get("updated_at").is_none());

    Ok(())
}

#[laravel::test]
async fn an_update_that_changes_nothing_records_nothing(_app: Application) -> laravel::Result<()> {
    let mut role = Role::factory().state(|role, _| role.name("editor")).create().await?;

    update!(role { name: "editor" }).await?;

    assert!(entries("role.updated").await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn soft_deleting_records_a_deletion(_app: Application) -> laravel::Result<()> {
    let mut role = Role::factory().create().await?;

    role.soft_delete().await?;

    only_entry("role.deleted").await?;
    assert!(entries("role.updated").await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn deleting_a_row_records_a_deletion(_app: Application) -> laravel::Result<()> {
    let role = Role::factory().create().await?;
    let resource = Resource::factory().create().await?;
    role.give_permission_to(&resource, Action::Read, vec![String::from("title")], None, None, None)
        .await?;

    assert!(role.revoke_permission_to(resource.id, Action::Read).await?);

    let entry = only_entry("permission.deleted").await?;

    assert_eq!(entry.scope.as_ref().unwrap()["role_id"], role.id.to_string());
    assert_eq!(entry.scope.as_ref().unwrap()["resource_id"], resource.id.to_string());
    assert!(Permission::query().get().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn user_secrets_never_reach_the_log(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;

    update!(user {
        password: "a-brand-new-password"
    })
    .await?;

    let created = only_entry("user.created").await?;
    assert!(created.data["attributes"].get("password").is_none());

    let updated = only_entry("user.updated").await?;
    assert_eq!(
        updated.data["changes"]["password"],
        json!({ "old": "[redacted]", "new": "[redacted]" })
    );

    Ok(())
}

#[laravel::test]
async fn assigning_and_revoking_a_role_is_recorded(_app: Application) -> laravel::Result<()> {
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;

    user.assign_role(&role).await?;
    user.remove_role(&role).await?;

    let assigned = only_entry("role.assigned").await?;
    assert_eq!(assigned.object_label(), "role:editor");
    assert_eq!(assigned.data, json!({ "role": "editor", "user": "ada@example.com" }));
    assert_eq!(
        assigned.scope,
        Some(json!({ "role_id": role.id.to_string(), "user_id": user.id.to_string() }))
    );

    only_entry("role.revoked").await?;

    Ok(())
}

#[laravel::test]
async fn the_acting_user_is_recorded_with_their_roles(_app: Application) -> laravel::Result<()> {
    let admin = Role::factory().state(|role, _| role.name("admin")).create().await?;
    let actor = User::factory()
        .state(|user, _| user.email("root@example.com"))
        .create()
        .await?;
    actor.assign_role(&admin).await?;

    ledger::acting_as(&actor).await?;
    ledger::source(Source::Api);
    Role::factory().state(|role, _| role.name("viewer")).create().await?;

    let entry = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("role.created") & LedgerEntry::object.is_not_null())
        .get()
        .await?
        .into_iter()
        .find(|entry| entry.object_label() == "role:viewer")
        .expect("viewer role was recorded");

    let subject = entry.subject.expect("actor recorded");
    assert_eq!(subject["email"], "root@example.com");
    assert_eq!(subject["id"], actor.id.to_string());
    assert_eq!(subject["roles"], json!(["admin"]));
    assert_eq!(entry.context, json!({ "source": "api" }));

    Ok(())
}

#[laravel::test]
async fn the_database_rejects_updates(_app: Application) -> laravel::Result<()> {
    LedgerEntry::factory().create().await?;

    let result = db::query!("update _ledger_entries set action = 'tampered'")
        .statement()
        .await;

    assert!(result.is_err());

    Ok(())
}

#[laravel::test]
async fn the_database_rejects_deletes(_app: Application) -> laravel::Result<()> {
    LedgerEntry::factory().create().await?;

    let result = db::query!("delete from _ledger_entries").statement().await;

    assert!(result.is_err());

    Ok(())
}

#[laravel::test]
async fn the_database_rejects_truncates(_app: Application) -> laravel::Result<()> {
    LedgerEntry::factory().create().await?;

    let result = db::query!("truncate _ledger_entries").statement().await;

    assert!(result.is_err());

    Ok(())
}

#[laravel::test]
async fn updating_a_users_roles_from_the_console_records_each_change(app: Application) -> laravel::Result<()> {
    let editor = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let viewer = Role::factory().state(|role, _| role.name("viewer")).create().await?;
    let user = User::factory()
        .state(|user, _| user.email("ada@example.com"))
        .create()
        .await?;
    user.assign_role(&editor).await?;

    app.command(&format!("users:update {}", user.id))
        .expects_question("Name of the user", user.name.as_str())
        .expects_question("Email address", "ada@example.com")
        .expects_confirmation("Change the password?", false)
        .expects_multiselect("Roles", [viewer.id])
        .expects_confirmation("Update user `ada@example.com`?", true)
        .await
        .assert_successful();

    let revoked = only_entry("role.revoked").await?;
    assert_eq!(revoked.object_label(), "role:editor");

    let assigned = entries("role.assigned").await?;
    assert_eq!(assigned.len(), 2);
    assert!(assigned.iter().any(|entry| entry.object_label() == "role:viewer"));

    Ok(())
}

#[laravel::test]
async fn detaching_a_field_from_its_resources_is_recorded(_app: Application) -> laravel::Result<()> {
    let field = Field::factory().create().await?;
    let resource = Resource::factory().create().await?;
    field.resources().attach(&resource).await?;
    ledger::record_link(Link::Attached, &field, &resource).await?;

    field.detach_all().await?;

    let entry = only_entry("field.detached").await?;
    assert_eq!(entry.scope.as_ref().unwrap()["resource_id"], resource.id.to_string());
    assert_eq!(entry.scope.as_ref().unwrap()["field_id"], field.id.to_string());

    Ok(())
}
