use app::models::{Webhook, WebhookDelivery};
use laravel::queue;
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

#[laravel::test]
async fn deleted_webhooks_are_not_found(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let mut webhook = Webhook::factory().create().await?;
    webhook.soft_delete().await?;
    let path = format!("/console/webhooks/{}", webhook.id);

    app.get(&path).acting_as(&admin).await.assert_not_found();
    app.patch(&path)
        .acting_as(&admin)
        .json(json!({ "enabled": false }))
        .await
        .assert_not_found();
    app.delete(&path).acting_as(&admin).await.assert_not_found();
    app.post(format!("{path}/tests"))
        .acting_as(&admin)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn console_retries_only_failed_deliveries_on_a_live_webhook(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let queue = queue::fake();
    let webhook = Webhook::factory().create().await?;
    let webhook_id = webhook.id;

    for status in ["pending", "succeeded"] {
        let delivery = WebhookDelivery::factory()
            .state(move |delivery, _| delivery.webhook_id(webhook_id).status(status))
            .create()
            .await?;

        let refused = app
            .post(format!("/console/webhook-deliveries/{}/retries", delivery.id))
            .acting_as(&admin)
            .await;
        refused.assert_redirect();

        app.get(format!("/console/webhooks/{webhook_id}"))
            .acting_as(&admin)
            .with_cookies_from(&refused)
            .await
            .assert_inertia()
            .flash("error", "Only failed deliveries can be retried.");

        assert_eq!(WebhookDelivery::find_or_fail(delivery.id).await?.status, status);
    }
    queue.assert_nothing_pushed();

    let failed = WebhookDelivery::factory()
        .state(move |delivery, _| delivery.webhook_id(webhook_id).status("failed"))
        .create()
        .await?;

    app.post(format!("/console/webhook-deliveries/{}/retries", failed.id))
        .acting_as(&admin)
        .await
        .assert_redirect();

    assert_eq!(WebhookDelivery::find_or_fail(failed.id).await?.status, "pending");
    queue.assert_pushed_times::<app::jobs::SendWebhook>(1);

    let mut gone = webhook;
    gone.soft_delete().await?;
    let orphan = WebhookDelivery::factory()
        .state(move |delivery, _| delivery.webhook_id(webhook_id).status("failed"))
        .create()
        .await?;
    app.post(format!("/console/webhook-deliveries/{}/retries", orphan.id))
        .acting_as(&admin)
        .await
        .assert_not_found();

    Ok(())
}
