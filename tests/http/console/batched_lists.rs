use std::sync::{Arc, Mutex};

use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::models::{
    AccessToken, Field, LedgerEntry, Resource, Role, User, Webhook, WebhookDelivery, WebhookDeliveryAttempt,
};
use app::support::authz::Action;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::Value;

use super::create_admin;

fn record_statements() -> Arc<Mutex<Vec<String>>> {
    let statements = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&statements);
    db::listen(move |query| sink.lock().expect("statements").push(query.sql.clone()));
    statements
}

fn take(statements: &Mutex<Vec<String>>) -> Vec<String> {
    std::mem::take(&mut *statements.lock().expect("statements"))
}

async fn role(name: &'static str) -> laravel::Result<Role> {
    Role::factory().state(move |role, _| role.name(name)).create().await
}

async fn resource(name: &str) -> laravel::Result<Resource> {
    resources::create(NewResource {
        name: name.to_string(),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await
}

async fn field(name: &str) -> laravel::Result<Field> {
    fields::create(FieldInput {
        name: name.to_string(),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await
}

async fn token(user: &User, expires_at: Timestamp, revoked_at: Option<Timestamp>) -> laravel::Result<()> {
    let user_id = user.id;
    AccessToken::factory()
        .state(move |token, _| token.user_id(user_id).expires_at(expires_at).revoked_at(revoked_at))
        .create()
        .await?;
    Ok(())
}

async fn delivery(webhook: &Webhook, status: &'static str, created_at: Timestamp) -> laravel::Result<WebhookDelivery> {
    let webhook_id = webhook.id;
    WebhookDelivery::factory()
        .state(move |delivery, _| delivery.webhook_id(webhook_id).status(status).created_at(created_at))
        .create()
        .await
}

fn row<'a>(rows: &'a Value, key: &str, value: &str) -> &'a Value {
    rows.as_array()
        .expect("rows")
        .iter()
        .find(|row| row[key] == value)
        .expect("matching row")
}

#[laravel::test]
async fn users_list_live_roles_and_active_token_counts(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let user = User::factory().create().await?;
    let (writer, editor, mut gone) = (role("writer").await?, role("editor").await?, role("gone").await?);
    for held in [&writer, &editor, &gone] {
        user.assign_role(held).await?;
    }
    gone.soft_delete().await?;

    let now = laravel::now().timestamp();
    token(&user, now.plus(1.hour()), None).await?;
    token(&user, now.plus(2.hours()), None).await?;
    token(&user, now.plus(1.hour()), Some(now)).await?;
    token(&user, now.minus(1.hour()), None).await?;

    let page = app
        .get("/console/users")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    let users = &page.page().props["users"];

    let listed = row(users, "email", &user.email);
    assert_eq!(listed["roles"], json!(["editor", "writer"]));
    assert_eq!(listed["activeTokens"], 2);
    assert_eq!(row(users, "email", &admin.email)["activeTokens"], 0);

    Ok(())
}

#[laravel::test]
async fn webhooks_show_their_latest_delivery_and_ordered_attempts(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let busy = Webhook::factory().state(|hook, _| hook.name("busy")).create().await?;
    Webhook::factory().state(|hook, _| hook.name("idle")).create().await?;

    let now = laravel::now().timestamp();
    let latest = delivery(&busy, "succeeded", now).await?;
    let earlier = delivery(&busy, "failed", now.minus(1.hour())).await?;
    for (delivery_id, number) in [(latest.id, 2), (earlier.id, 1), (latest.id, 1)] {
        WebhookDeliveryAttempt::factory()
            .state(move |attempt, _| attempt.delivery_id(delivery_id).attempt(number))
            .create()
            .await?;
    }

    app.get("/console/webhooks")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("webhooks.0.lastDeliveryStatus", "succeeded")
        .equals("webhooks.1.lastDeliveryStatus", Value::Null)
        .equals("webhooks.1.lastDeliveryAt", Value::Null);

    app.get(format!("/console/webhooks/{}", busy.id))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("webhook.lastDeliveryStatus", "succeeded")
        .has_count("attempts", 3)
        .equals("attempts.0.deliveryId", latest.id.to_string())
        .equals("attempts.0.attempt", 1)
        .equals("attempts.1.attempt", 2)
        .equals("attempts.2.deliveryId", earlier.id.to_string());

    Ok(())
}

#[laravel::test]
async fn permissions_and_fields_show_counts_and_live_bindings(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    role("unused").await?;
    let posts = resource("posts").await?;
    let notes = resource("notes").await?;
    let mut archived = resource("archived").await?;
    let title = field("title").await?;
    let body = field("body").await?;
    let mut dropped = field("dropped").await?;
    for target in [&posts, &notes, &archived] {
        fields::attach(&title, target, Binding::default()).await?;
    }
    fields::attach(&body, &posts, Binding::default()).await?;
    fields::attach(&dropped, &posts, Binding::default()).await?;
    dropped.soft_delete().await?;
    archived.soft_delete().await?;

    let page = app
        .get("/console/permissions")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    let props = &page.page().props;
    assert_eq!(row(&props["roles"], "name", "admin")["userCount"], 1);
    assert_eq!(row(&props["roles"], "name", "unused")["userCount"], 0);
    assert_eq!(
        row(&props["resources"], "name", "posts")["fields"],
        json!(["body", "title"])
    );

    let page = app
        .get("/console/fields")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(
        row(&page.page().props["fields"], "name", "title")["usedBy"],
        json!(["notes", "posts"])
    );

    Ok(())
}

#[laravel::test]
async fn list_pages_run_a_fixed_number_of_queries(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let title = field("title").await?;
    let pages = [
        "/console/users",
        "/console/webhooks",
        "/console/permissions",
        "/console/fields",
    ];

    let seed = async |index: usize| -> laravel::Result<()> {
        let held = Role::factory()
            .state(move |role, _| role.name(format!("role_{index}")))
            .create()
            .await?;
        User::factory().create().await?.assign_role(&held).await?;
        fields::attach(&title, &resource(&format!("things_{index}")).await?, Binding::default()).await?;
        let hook = Webhook::factory()
            .state(move |hook, _| hook.name(format!("hook_{index}")))
            .create()
            .await?;
        delivery(&hook, "succeeded", laravel::now().timestamp()).await?;
        Ok(())
    };

    seed(0).await?;
    let statements = record_statements();
    let mut before = Vec::new();
    for path in pages {
        app.get(path).acting_as(&admin).await.assert_ok();
        take(&statements);
        app.get(path).acting_as(&admin).await.assert_ok();
        before.push(take(&statements).len());
    }

    seed(1).await?;
    seed(2).await?;
    for (path, expected) in pages.into_iter().zip(before) {
        app.get(path).acting_as(&admin).await.assert_ok();
        take(&statements);
        app.get(path).acting_as(&admin).await.assert_ok();
        let after = take(&statements);
        assert_eq!(after.len(), expected, "{path}: {after:#?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_console_page_reads_the_callers_roles_once(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    resource("posts").await?;
    let path = "/console/resources/posts/records";
    app.get(path).acting_as(&admin).await.assert_ok();

    let statements = record_statements();
    app.get(path).acting_as(&admin).await.assert_ok();

    let lookups = take(&statements)
        .into_iter()
        .filter(|sql| sql.contains("_role_user"))
        .collect::<Vec<_>>();
    assert_eq!(lookups.len(), 1, "{lookups:#?}");

    Ok(())
}

#[laravel::test]
async fn revoked_console_access_applies_on_the_next_request(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    app.get("/console/users").acting_as(&admin).await.assert_ok();

    admin.remove_role(&admin_role).await?;

    app.get("/console/users").acting_as(&admin).await.assert_forbidden();
    assert!(admin.live_roles_once().await?.is_empty());
    admin.assign_role(&admin_role).await?;
    assert_eq!(admin.live_roles_once().await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn console_writes_record_the_callers_roles(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    admin.assign_role(&role("writer").await?).await?;

    app.post("/console/roles")
        .acting_as(&admin)
        .json(json!({ "name": "editor" }))
        .await
        .assert_redirect();

    let entry = LedgerEntry::query()
        .filter(LedgerEntry::action.eq("role.created"))
        .order_by(LedgerEntry::occurred_at.desc())
        .first_or_fail()
        .await?;
    assert_eq!(entry.subject.expect("actor")["roles"], json!(["admin", "writer"]));

    Ok(())
}

#[laravel::test]
async fn resource_counts_keep_their_order_across_many_resources(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let now = laravel::now().timestamp();

    for (name, records) in [
        ("delta", 4),
        ("alpha", 1),
        ("echo", 5),
        ("bravo", 2),
        ("charlie", 3),
        ("foxtrot", 6),
    ] {
        let created = resource(name).await?;
        permissions::grant(&admin_role, &created, Action::Read, Rules::default()).await?;
        for _ in 0..records {
            db::table(name)
                .insert(db::values! {
                    id: Uuid::new_v4(),
                    data: db::Value::json(json!({})),
                    created_at: now,
                    updated_at: now,
                })
                .await?;
        }
    }
    let pending = Resource::factory()
        .state(|resource, _| resource.name("zulu"))
        .create()
        .await?;
    permissions::grant(&admin_role, &pending, Action::Read, Rules::default()).await?;

    let summary = |rows: &Value| {
        rows.as_array()
            .expect("resources")
            .iter()
            .map(|row| {
                (
                    row["name"].as_str().unwrap_or_default().to_string(),
                    row["recordCount"].as_i64().unwrap_or(-1),
                )
            })
            .collect::<Vec<_>>()
    };
    let expected = [
        ("alpha", 1),
        ("bravo", 2),
        ("charlie", 3),
        ("delta", 4),
        ("echo", 5),
        ("foxtrot", 6),
    ]
    .map(|(name, count)| (name.to_string(), count))
    .to_vec();

    let index = app
        .get("/console/resources")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    let mut listed = expected.clone();
    listed.push((String::from("zulu"), 0));
    assert_eq!(summary(&index.page().props["resources"]), listed);

    let dashboard = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();
    let mut ranked = expected;
    ranked.reverse();
    ranked.push((String::from("zulu"), 0));
    assert_eq!(summary(&dashboard.page().props["resources"]), ranked);
    dashboard.equals("resources.6.provisioned", false);

    Ok(())
}
