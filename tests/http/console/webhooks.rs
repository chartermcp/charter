use app::models::Webhook;
use laravel::testing::prelude::*;

use super::create_admin;

#[laravel::test]
async fn guests_cannot_open_webhooks(app: Application) -> laravel::Result<()> {
    app.get("/console/webhooks").await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn admin_can_create_and_view_a_webhook(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    app.post("/console/webhooks")
        .acting_as(&admin)
        .json(json!({
            "name": "notify",
            "url": "https://hooks.example.com/charter",
            "events": ["record.*"],
            "headers": [{ "name": "Authorization", "value_env": "CHARTER_WEBHOOK_NOTIFY_AUTH" }],
        }))
        .await
        .assert_redirect_to("/console/webhooks");

    let webhook = Webhook::find_live_by_name_or_fail("notify").await?;

    app.get("/console/webhooks")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .component("console/webhooks/Index")
        .has("eventCatalog");

    app.get(format!("/console/webhooks/{}", webhook.id))
        .acting_as(&admin)
        .await
        .assert_inertia()
        .component("console/webhooks/Show")
        .has("eventCatalog");

    app.post("/console/webhooks")
        .acting_as(&admin)
        .json(json!({
            "name": "bad",
            "url": "https://hooks.example.com/charter",
            "events": ["record.*"],
            "headers": [{ "name": "Authorization", "value_env": "Bearer plaintext" }],
        }))
        .await
        .assert_invalid(&["headers"]);

    app.post("/console/webhooks")
        .acting_as(&admin)
        .json(json!({
            "name": "typo",
            "url": "https://hooks.example.com/charter",
            "events": ["record.creatd"],
        }))
        .await
        .assert_invalid(&["events"]);

    assert!(Webhook::find_live_by_name_or_fail("bad").await.is_err());
    assert!(Webhook::find_live_by_name_or_fail("typo").await.is_err());

    Ok(())
}
