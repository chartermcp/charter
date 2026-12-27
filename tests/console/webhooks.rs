use app::actions::webhooks::{self as webhook_actions, NewWebhook};
use app::models::{Webhook, WebhookDelivery, WebhookHeader};
use app::support::webhooks::{self, DEFAULT_SECRET_ENV};
use laravel::http::client;
use laravel::queue;
use laravel::testing::prelude::*;

#[laravel::test]
async fn creating_a_webhook_via_cli_persists_it(app: Application) -> laravel::Result<()> {
    app.command("webhooks:create notify https://hooks.example.com/charter record.*")
        .await
        .assert_successful()
        .assert_error_output_contains("Webhook notify created successfully");

    let webhook = Webhook::find_live_by_name_or_fail("notify").await?;
    assert_eq!(webhook.url, "https://hooks.example.com/charter");
    assert_eq!(webhook.event_list(), vec!["record.*"]);
    assert!(webhook.secret_env.is_none());

    Ok(())
}

#[laravel::test]
async fn listing_viewing_and_deleting_webhooks(app: Application) -> laravel::Result<()> {
    Webhook::factory()
        .state(|webhook, _| webhook.name("billing").url("https://billing.example.com/charter"))
        .create()
        .await?;

    app.command("webhooks:list")
        .await
        .assert_successful()
        .assert_output_contains("billing");

    app.command("webhooks:view billing")
        .await
        .assert_successful()
        .assert_output_contains("CHARTER_WEBHOOK_SECRET");

    app.command("webhooks:disable billing").await.assert_successful();
    assert!(!Webhook::find_live_by_name_or_fail("billing").await?.enabled);

    app.command("webhooks:enable billing").await.assert_successful();
    app.command("webhooks:delete billing")
        .expects_confirmation("Delete webhook billing?", true)
        .await
        .assert_successful();

    assert!(Webhook::find_live_by_name_or_fail("billing").await.is_err());

    Ok(())
}

#[laravel::test]
async fn unknown_event_names_are_rejected(app: Application) -> laravel::Result<()> {
    app.command("webhooks:create notify https://hooks.example.com/charter record.creatd")
        .await
        .assert_failed()
        .assert_error_output_contains("unknown event `record.creatd`");

    assert!(Webhook::find_live_by_name_or_fail("notify").await.is_err());

    Ok(())
}

#[laravel::test]
async fn literal_header_values_are_rejected(_app: Application) -> laravel::Result<()> {
    let error = webhook_actions::create_webhook(NewWebhook {
        name: String::from("notify"),
        url: String::from("https://hooks.example.com/charter"),
        enabled: true,
        events: vec![String::from("record.*")],
        secret_env: None,
        headers: vec![WebhookHeader {
            name: String::from("Authorization"),
            value_env: String::from("Bearer secret-token"),
        }],
    })
    .await
    .expect_err("literal header values must be refused");

    assert!(error.to_string().contains("environment variable name"));

    Ok(())
}

#[laravel::test]
async fn matching_ledger_writes_enqueue_only_subscribed_webhooks(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let http = client::fake();

    Webhook::factory()
        .state(|webhook, _| {
            webhook
                .name("records")
                .events(json!(["record.*"]))
                .url("https://hooks.example.com/records")
        })
        .create()
        .await?;
    Webhook::factory()
        .state(|webhook, _| {
            webhook
                .name("schema")
                .events(json!(["resource.created"]))
                .url("https://hooks.example.com/schema")
        })
        .create()
        .await?;

    app::support::ledger::record(app::support::ledger::Entry::new("record.created")).await?;

    let deliveries = WebhookDelivery::query().get().await?;
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].event, "record.created");
    queue.assert_pushed::<app::jobs::SendWebhook>();
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn deliveries_are_signed_and_keep_the_same_id_across_retries(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with("hooks.example.com/*", client::sequence().push(500).push(200));

    let webhook = Webhook::factory()
        .state(|webhook, _| webhook.name("notify").events(json!(["record.created"])))
        .create()
        .await?;

    let delivery = webhooks::enqueue_ping(&webhook).await?;
    let delivery = WebhookDelivery::query()
        .filter(WebhookDelivery::id.eq(delivery.id))
        .first_or_fail()
        .await?;

    assert_eq!(delivery.status, "succeeded");
    assert_eq!(delivery.attempts, 2);

    let sent = http.recorded();
    assert_eq!(sent.len(), 2);
    let first_id = sent[0].0.header("Webhook-Id").expect("id");
    let second_id = sent[1].0.header("Webhook-Id").expect("id");
    assert_eq!(first_id, second_id);
    assert_eq!(first_id, delivery.id.to_string());
    assert_eq!(sent[0].0.body(), sent[1].0.body());

    let expected = webhooks::sign("testing-webhook-secret", sent[0].0.body());
    assert_eq!(sent[0].0.header("Signature"), Some(expected.as_str()));

    Ok(())
}

#[laravel::test]
async fn three_failures_mark_the_delivery_failed(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("hooks.example.com/*", 500);

    let webhook = Webhook::factory()
        .state(|webhook, _| webhook.name("notify").events(json!(["record.created"])))
        .create()
        .await?;

    let delivery = webhooks::enqueue_ping(&webhook).await?;
    let delivery = WebhookDelivery::query()
        .filter(WebhookDelivery::id.eq(delivery.id))
        .first_or_fail()
        .await?;

    assert_eq!(delivery.status, "failed");
    assert_eq!(delivery.attempts, 3);

    Ok(())
}

fn billing_secret() -> Application {
    app::testing::configure()
        .with_env("CHARTER_WEBHOOK_BILLING_SECRET", "billing-secret")
        .create()
}

#[laravel::test(app = billing_secret)]
async fn secret_env_overrides_the_default_signing_secret(_app: Application) -> laravel::Result<()> {
    let http = client::fake();

    let webhook = Webhook::factory()
        .state(|webhook, _| {
            webhook
                .name("billing")
                .secret_env("CHARTER_WEBHOOK_BILLING_SECRET")
                .events(json!(["record.created"]))
        })
        .create()
        .await?;

    webhooks::enqueue_ping(&webhook).await?;

    http.assert_sent(|request| {
        let expected = webhooks::sign("billing-secret", request.body());
        request.header("Signature") == Some(expected.as_str())
    });

    Ok(())
}

#[laravel::test]
async fn missing_env_is_reported_without_values(_app: Application) -> laravel::Result<()> {
    let webhook = Webhook::factory()
        .state(|webhook, _| {
            webhook.name("notify").headers(json!([{
                "name": "Authorization",
                "valueEnv": "CHARTER_WEBHOOK_NOTIFY_AUTH"
            }]))
        })
        .create()
        .await?;

    let missing = webhooks::missing_env(&webhook);
    assert!(missing.iter().any(|name| name == "CHARTER_WEBHOOK_NOTIFY_AUTH"));
    assert!(!missing.iter().any(|name| name == DEFAULT_SECRET_ENV));

    Ok(())
}

#[laravel::test]
async fn retry_resends_a_failed_delivery(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "hooks.example.com/*",
        client::sequence().push(500).push(500).push(500).push(200),
    );

    let webhook = Webhook::factory()
        .state(|webhook, _| webhook.name("notify").events(json!(["record.created"])))
        .create()
        .await?;
    let delivery = webhooks::enqueue_ping(&webhook).await?;
    let delivery = WebhookDelivery::query()
        .filter(WebhookDelivery::id.eq(delivery.id))
        .first_or_fail()
        .await?;
    assert_eq!(delivery.status, "failed");

    app_retry(&delivery).await?;

    let delivery = WebhookDelivery::query()
        .filter(WebhookDelivery::id.eq(delivery.id))
        .first_or_fail()
        .await?;
    assert_eq!(delivery.status, "succeeded");
    http.assert_sent_count(4);

    Ok(())
}

async fn app_retry(delivery: &WebhookDelivery) -> laravel::Result<()> {
    webhooks::retry(delivery.clone()).await?;
    Ok(())
}
