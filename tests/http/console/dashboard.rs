use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::models::{AccessToken, LedgerEntry, Resource};
use app::support::authz::Action;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};

use super::create_admin;

#[laravel::test]
async fn dashboard_renders_setup_progress_on_an_empty_install(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    assert_eq!(page.page().component, "console/dashboard/Index");
    page.equals("resources", json!([]))
        .equals("totals.resources", 0)
        .equals("totals.records", 0)
        .equals("totals.activeTokens", 0)
        .equals("attention", json!([]))
        .equals("setup.hasResource", false)
        .equals("setup.hasFieldsAttached", false)
        .equals("setup.hasPermission", false)
        .equals("setup.hasActiveToken", false)
        .equals("connection.docsEnabled", true)
        .equals("connection.openapiEnabled", true);

    page.equals("window", "7d")
        .equals("kpis.records.total", 0)
        .equals("kpis.records.addedInWindow", 0)
        .equals("kpis.resources.total", 0)
        .equals("kpis.resources.fields", 0)
        .equals("kpis.activeTokens.total", 0)
        .equals("recordActivity.periodTotal", 0)
        .equals("resourceDistribution.totalResources", 0)
        .equals("resourceDistribution.totalBindings", 0);

    let empty_slices = page.page().props["auditSources"]["slices"]
        .as_array()
        .expect("auditSources.slices should be an array");
    assert_eq!(empty_slices.len(), 4);
    assert_eq!(
        empty_slices
            .iter()
            .map(|slice| slice["source"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["console", "mcp", "cli", "api"]
    );

    let empty_pulse = page.page().props["ledgerPulse"]["days"]
        .as_array()
        .expect("ledgerPulse.days should be an array");
    assert_eq!(empty_pulse.len(), 14);

    let props = &page.page().props;

    let base_url = props["connection"]["baseUrl"]
        .as_str()
        .expect("connection.baseUrl should be a string");
    assert!(base_url.starts_with("http"), "baseUrl should be absolute: {base_url}");
    assert!(
        !base_url.ends_with('/'),
        "baseUrl should not end with a slash: {base_url}"
    );

    Ok(())
}

#[laravel::test]
async fn dashboard_lists_resources_totals_attention_and_recent_changes(app: Application) -> laravel::Result<()> {
    let (admin, admin_role) = create_admin().await?;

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
        read_only: true,
        allow_anonymous_access: false,
    })
    .await?;
    let _events = resources::create(NewResource {
        name: String::from("events"),
        enabled: false,
        description: None,
        read_only: false,
        allow_anonymous_access: true,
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

    // Tokens: 1 healthy active, 2 expiring within 7d, 1 expired, 1 revoked.
    let admin_id = admin.id;
    let admin_email = admin.email.clone();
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
                .name("nightly-sync")
                .expires_at(now.plus(5.days()))
        })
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

    // Token creation records its own ledger entries, so place these changes after them.
    let latest = laravel::now().timestamp().plus(1.hour());
    for offset in 0..6 {
        let occurred_at = latest.minus(offset.minutes());
        let subject = if offset == 0 {
            Some(json!({ "id": admin_id.to_string(), "email": admin_email }))
        } else {
            None
        };
        LedgerEntry::factory()
            .state(move |entry, _| {
                entry
                    .action("field.attached")
                    .subject(subject.clone())
                    .object(Some(json!({ "type": "field", "label": "status" })))
                    .scope(Some(json!({ "resource": "articles" })))
                    .context(json!({ "source": "cli" }))
                    .occurred_at(occurred_at)
            })
            .create()
            .await?;
    }

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    page.equals("window", "7d")
        .equals("totals.resources", 4)
        .equals("totals.records", 6)
        .equals("totals.activeTokens", 3)
        .equals("setup.hasResource", true)
        .equals("setup.hasFieldsAttached", true)
        .equals("setup.hasPermission", true)
        .equals("setup.hasActiveToken", true)
        .equals("kpis.records.total", 6)
        .equals("kpis.records.addedInWindow", 6)
        .equals("kpis.records.resourceCount", 4)
        .equals("kpis.records.deltaLabel", "in 7 days")
        .equals("kpis.resources.total", 4)
        .equals("kpis.resources.fields", 1)
        .equals("kpis.activeTokens.total", 3)
        .equals("kpis.activeTokens.expiringSoon", 2)
        .equals("kpis.activeTokens.nextExpiring.name", "ci-deploy")
        .equals("recordActivity.periodTotal", 6);

    let activity = &page.page().props["recordActivity"];
    let series = activity["series"]
        .as_array()
        .expect("recordActivity.series should be an array");
    assert_eq!(
        series
            .iter()
            .map(|item| item["key"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["articles", "customers", "events", "pending_table"]
    );
    let buckets = activity["buckets"]
        .as_array()
        .expect("recordActivity.buckets should be an array");
    assert_eq!(buckets.len(), 7);
    assert_eq!(buckets[6]["total"], 6);

    let props = &page.page().props;
    let resources = props["resources"].as_array().expect("resources should be an array");
    let names = resources
        .iter()
        .map(|resource| resource["name"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(names, ["articles", "customers", "events", "pending_table"]);

    assert_eq!(resources[0]["href"], "/console/resources/articles/records");
    assert_eq!(resources[0]["recordCount"], 3);
    assert_eq!(resources[0]["fieldCount"], 1);
    assert_eq!(resources[0]["provisioned"], true);
    assert_eq!(resources[0]["enabled"], true);
    assert_eq!(resources[0]["readOnly"], false);
    assert_eq!(resources[0]["allowAnonymousAccess"], false);

    assert_eq!(resources[1]["recordCount"], 2);
    assert_eq!(resources[1]["fieldCount"], 1);
    assert_eq!(resources[1]["readOnly"], true);

    assert_eq!(resources[2]["recordCount"], 1);
    assert_eq!(resources[2]["fieldCount"], 0);
    assert_eq!(resources[2]["enabled"], false);
    assert_eq!(resources[2]["allowAnonymousAccess"], true);

    assert_eq!(resources[3]["recordCount"], 0);
    assert_eq!(resources[3]["provisioned"], false);

    let attention = props["attention"].as_array().expect("attention should be an array");
    let attention_summary = attention
        .iter()
        .map(|item| {
            (
                item["kind"].as_str().unwrap_or_default(),
                item["message"].as_str().unwrap_or_default(),
                item["href"].as_str().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        attention_summary,
        [
            (
                "expiringTokens",
                "\"ci-deploy\" and 1 other token expire within 7 days",
                "/console/tokens"
            ),
            (
                "missingTable",
                "pending_table is not ready yet",
                "/console/resources/pending_table/records"
            ),
            (
                "disabledResource",
                "events is disabled",
                "/console/resources/events/records"
            ),
        ]
    );
    assert_eq!(attention[0]["linkLabel"], "API Tokens →");
    assert_eq!(attention[1]["linkLabel"], "Open resource →");

    let recent = props["recentChanges"]
        .as_array()
        .expect("recentChanges should be an array");
    assert_eq!(recent.len(), 5);
    assert_eq!(recent[0]["action"], "field.attached");
    assert_eq!(recent[0]["objectLabel"], "field:status");
    assert_eq!(recent[0]["actor"], admin_email);
    assert_eq!(recent[0]["source"], "cli");
    assert!(recent[0]["relativeTime"].as_str().is_some_and(|time| !time.is_empty()));
    assert_eq!(recent[1]["actor"], "system");
    assert!(recent.iter().all(|entry| entry["action"] == "field.attached"));

    let sources = props["auditSources"]["slices"]
        .as_array()
        .expect("auditSources.slices should be an array");
    assert_eq!(
        sources
            .iter()
            .map(|slice| slice["source"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["console", "mcp", "cli", "api"]
    );
    let cli = sources
        .iter()
        .find(|slice| slice["source"] == "cli")
        .expect("cli source slice");
    assert!(cli["count"].as_u64().is_some_and(|count| count >= 6));
    assert_eq!(cli["topAction"], "field.attached");
    assert_eq!(
        props["auditSources"]["total"].as_u64(),
        props["kpis"]["auditEntries"]["inWindow"].as_u64()
    );

    let distribution = props["resourceDistribution"]["items"]
        .as_array()
        .expect("resourceDistribution.items should be an array");
    assert_eq!(distribution.len(), 4);
    assert_eq!(distribution[0]["name"], "articles");
    assert_eq!(distribution[0]["href"], "/console/resources/articles/records");
    assert_eq!(distribution[0]["totalRecords"], 3);
    assert_eq!(distribution[0]["addedInWindow"], 3);
    assert_eq!(distribution[0]["fieldBindings"], 1);
    assert_eq!(props["resourceDistribution"]["totalResources"], 4);
    assert_eq!(props["resourceDistribution"]["totalBindings"], 2);

    let pulse_days = props["ledgerPulse"]["days"]
        .as_array()
        .expect("ledgerPulse.days should be an array");
    assert_eq!(pulse_days.len(), 14);
    let today_pulse = pulse_days.last().expect("pulse should include today");
    assert!(today_pulse["schema"].as_u64().is_some_and(|count| count >= 6));

    Ok(())
}

#[laravel::test]
async fn dashboard_flags_resources_without_active_tokens(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    resources::create(NewResource {
        name: String::from("articles"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    page.equals("totals.activeTokens", 0)
        .equals("setup.hasActiveToken", false)
        .equals(
            "attention",
            json!([{
                "kind": "noActiveTokens",
                "message": "There are no active API tokens",
                "href": "/console/tokens",
                "linkLabel": "API Tokens →",
            }]),
        );

    Ok(())
}

#[laravel::test]
async fn dashboard_names_a_single_token_expiring_within_seven_days(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let now = laravel::now().timestamp();
    let admin_id = admin.id;

    AccessToken::factory()
        .state(move |token, _| token.user_id(admin_id).name("ci-deploy").expires_at(now.plus(2.days())))
        .create()
        .await?;

    let page = app.get("/console").acting_as(&admin).await.assert_ok().assert_inertia();

    page.equals("attention.0.kind", "expiringTokens")
        .equals("attention.0.message", "\"ci-deploy\" expires within 7 days");
    assert_eq!(
        page.page().props["attention"].as_array().map(Vec::len),
        Some(1),
        "an empty install without resources should not ask for active tokens"
    );

    Ok(())
}

#[laravel::test]
async fn dashboard_honors_the_selected_chart_window(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    resources::create(NewResource {
        name: String::from("articles"),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    let now = laravel::now().timestamp();
    db::table("articles")
        .insert(db::values! {
            id: Uuid::new_v4(),
            data: db::Value::json(json!({ "title": "Windowed article" })),
            created_at: now,
            updated_at: now,
        })
        .await?;

    let page = app
        .get("/console?window=24h")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();

    page.equals("window", "24h")
        .equals("kpis.records.deltaLabel", "in 24 hours")
        .equals("kpis.records.addedInWindow", 1)
        .equals("kpis.auditEntries.meta", "All ledger entries in the last 24 hours")
        .equals("recordActivity.periodTotal", 1)
        .equals("resourceDistribution.items.0.addedInWindow", 1);

    let buckets = page.page().props["recordActivity"]["buckets"]
        .as_array()
        .expect("recordActivity.buckets should be an array");
    assert_eq!(buckets.len(), 24);

    let pulse_days = page.page().props["ledgerPulse"]["days"]
        .as_array()
        .expect("ledgerPulse.days should be an array");
    assert_eq!(pulse_days.len(), 14);

    Ok(())
}
