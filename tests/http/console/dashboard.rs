use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::models::{AccessToken, LedgerEntry, Resource, User};
use app::support::authz::Action;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};

use super::create_admin;

#[laravel::test]
async fn dashboard_renders_empty_state_cleanly(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    assert_eq!(page.page().component, "console/dashboard/Index");
    page.equals("window", "7d")
        .equals("windowLabel", "7d")
        .equals("kpis.liveRecords.total", 0)
        .equals("kpis.liveRecords.addedInWindow", 0)
        .equals("kpis.liveRecords.resourceCount", 0)
        .equals("kpis.schemaSurface.resources", 0)
        .equals("kpis.schemaSurface.fields", 0)
        .equals("kpis.schemaSurface.bindings", 0)
        .equals("kpis.accessAndTokens.activeTokens", 0)
        .equals("kpis.accessAndTokens.totalUsers", 1)
        .equals("kpis.accessAndTokens.verifiedUsers", 1)
        .equals("posture.appEnv", "test");

    let buckets = page.page().props["recordActivity"]["buckets"]
        .as_array()
        .expect("recordActivity.buckets should be an array");
    assert_eq!(buckets.len(), 7);

    let pulse_days = page.page().props["ledgerPulse"]["days"]
        .as_array()
        .expect("ledgerPulse.days should be an array");
    assert_eq!(pulse_days.len(), 14);

    Ok(())
}

#[laravel::test]
async fn dashboard_aggregates_real_records_schema_tokens_and_ledger_metrics(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;
    let _unverified = User::factory().unverified().create().await?;

    let articles = resources::create(NewResource {
        name: String::from("articles"),
        enabled: true,
        description: Some(String::from("Editorial articles")),
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;
    let customers = resources::create(NewResource {
        name: String::from("customers"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;
    let _events = resources::create(NewResource {
        name: String::from("events"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;
    // Resource row without a provisioned Postgres table to verify pending detection.
    let _pending = Resource::factory()
        .state(|resource, _| resource.name("pending_table"))
        .create()
        .await?;

    let title = fields::create(FieldInput {
        name: String::from("title"),
        content_type: Some(String::from("string")),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&title, &articles, Binding::default()).await?;
    fields::attach(&title, &customers, Binding::default()).await?;

    permissions::grant(&admin_role, &articles, Action::Read, Rules::default()).await?;

    let now = laravel::now().timestamp();
    // 3 live + 1 soft-deleted row in articles; 2 live rows in customers; 1 live row in events.
    for idx in 0..3 {
        db::table("articles")
            .insert(db::values! {
                id: Uuid::new_v4(),
                data: db::Value::json(json!({ "title": format!("Article {idx}") })),
                created_at: now,
                updated_at: now,
            })
            .await?;
    }
    db::table("articles")
        .insert(db::values! {
            id: Uuid::new_v4(),
            data: db::Value::json(json!({ "title": "Deleted article" })),
            created_at: now,
            updated_at: now,
            deleted_at: now,
        })
        .await?;
    for idx in 0..2 {
        db::table("customers")
            .insert(db::values! {
                id: Uuid::new_v4(),
                data: db::Value::json(json!({ "title": format!("Customer {idx}") })),
                created_at: now,
                updated_at: now,
            })
            .await?;
    }
    db::table("events")
        .insert(db::values! {
            id: Uuid::new_v4(),
            data: db::Value::json(json!({ "title": "Event 1" })),
            created_at: now,
            updated_at: now,
        })
        .await?;

    // Tokens: 1 healthy active, 1 expiring within 7d, 1 expired, 1 revoked.
    let admin_id = admin.id;
    AccessToken::factory()
        .state(move |token, _| {
            token
                .user_id(admin_id)
                .name("long-lived")
                .expires_at(now.plus(30.days()))
        })
        .create()
        .await?;
    AccessToken::factory()
        .state(move |token, _| token.user_id(admin_id).name("ci-deploy").expires_at(now.plus(3.days())))
        .create()
        .await?;
    AccessToken::factory()
        .state(move |token, _| {
            token
                .user_id(admin_id)
                .name("old-expired")
                .expires_at(now.minus(2.days()))
        })
        .create()
        .await?;
    AccessToken::factory()
        .state(move |token, _| {
            token
                .user_id(admin_id)
                .name("revoked-key")
                .expires_at(now.plus(10.days()))
                .revoked_at(Some(now))
        })
        .create()
        .await?;

    // Ledger entries from multiple sources and categories.
    LedgerEntry::factory()
        .state(move |entry, _| {
            entry
                .action("resource.updated")
                .context(json!({ "source": "console" }))
                .occurred_at(now)
        })
        .create()
        .await?;
    LedgerEntry::factory()
        .state(move |entry, _| {
            entry
                .action("token.created")
                .context(json!({ "source": "mcp" }))
                .occurred_at(now)
        })
        .create()
        .await?;

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    page.equals("kpis.liveRecords.total", 6)
        .equals("kpis.liveRecords.addedInWindow", 6)
        .equals("kpis.liveRecords.resourceCount", 4)
        .equals("kpis.schemaSurface.resources", 4)
        .equals("kpis.schemaSurface.fields", 1)
        .equals("kpis.schemaSurface.bindings", 2)
        .equals("kpis.schemaSurface.permissions", 1)
        .equals("kpis.schemaSurface.provisionedCount", 3)
        .equals("kpis.schemaSurface.unprovisionedCount", 1)
        .equals("kpis.accessAndTokens.activeTokens", 2)
        .equals("kpis.accessAndTokens.expiringSoonTokens", 1)
        .equals("kpis.accessAndTokens.expiredTokens", 1)
        .equals("kpis.accessAndTokens.revokedTokens", 1)
        .equals("kpis.accessAndTokens.totalUsers", 2)
        .equals("kpis.accessAndTokens.verifiedUsers", 1)
        .equals("kpis.accessAndTokens.nextExpiringToken.name", "ci-deploy");

    let props = &page.page().props;
    let series = props["recordActivity"]["series"]
        .as_array()
        .expect("series should be an array");
    assert_eq!(series.len(), 3);
    assert_eq!(series[0]["key"], "articles");
    assert_eq!(series[1]["key"], "customers");
    assert_eq!(series[2]["label"], "other (2)");

    let distribution = props["resourceDistribution"]["items"]
        .as_array()
        .expect("distribution items should be an array");
    assert_eq!(distribution.len(), 4);
    assert_eq!(distribution[0]["name"], "articles");
    assert_eq!(distribution[0]["totalRecords"], 3);
    assert_eq!(distribution[0]["provisioned"], true);
    assert_eq!(distribution[3]["name"], "pending_table");
    assert_eq!(distribution[3]["provisioned"], false);

    let slices = props["auditSources"]["slices"]
        .as_array()
        .expect("audit source slices should be an array");
    assert_eq!(slices.len(), 4);

    let recent = props["ledgerPulse"]["recent"]
        .as_array()
        .expect("recent ledger entries should be an array");
    assert!(!recent.is_empty() && recent.len() <= 4);

    Ok(())
}

#[laravel::test]
async fn dashboard_switches_time_windows_and_falls_back_on_invalid_window(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    let page_24h = app
        .get("/console?window=24h")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page_24h.equals("window", "24h");
    assert_eq!(
        page_24h.page().props["recordActivity"]["buckets"]
            .as_array()
            .unwrap()
            .len(),
        24
    );

    let page_30d = app
        .get("/console?window=30d")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page_30d.equals("window", "30d");
    assert_eq!(
        page_30d.page().props["recordActivity"]["buckets"]
            .as_array()
            .unwrap()
            .len(),
        30
    );

    let page_90d = app
        .get("/console?window=90d")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page_90d.equals("window", "90d");
    assert_eq!(
        page_90d.page().props["recordActivity"]["buckets"]
            .as_array()
            .unwrap()
            .len(),
        15
    );

    let page_invalid = app
        .get("/console?window=invalid")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page_invalid.equals("window", "7d");
    assert_eq!(
        page_invalid.page().props["recordActivity"]["buckets"]
            .as_array()
            .unwrap()
            .len(),
        7
    );

    Ok(())
}
