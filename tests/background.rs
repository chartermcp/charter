use std::sync::Arc;

use app::actions::pruning::{self, Pruned};
use app::events::{WebhookDispatching, WebhookSucceeded};
use app::jobs::SendWebhook;
use app::models::{AccessToken, LedgerEntry, Resource, Role, User, Webhook, WebhookDelivery, WebhookDeliveryAttempt};
use app::support::ledger::{self, Entry};
use app::support::registry::{self, Registry};
use app::support::{tokens, webhooks};
use laravel::event::Event;
use laravel::http::client;
use laravel::str::{Uuid, uuid7};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::{cache, db, queue};

#[laravel::test]
async fn fanout_queues_one_job_per_matching_webhook(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    webhook("first").await?;
    webhook("second").await?;

    ledger::record(Entry::new("record.created")).await?;

    let deliveries = WebhookDelivery::query().get().await?;
    assert_eq!(deliveries.len(), 2);
    queue.assert_pushed_times::<SendWebhook>(2);
    for delivery in deliveries {
        assert_eq!(delivery.payload["id"], delivery.id.to_string());
        queue.assert_pushed_where::<SendWebhook>(|job| job.delivery_id == delivery.id);
    }

    Ok(())
}

#[laravel::test]
async fn a_ping_carries_its_delivery_id(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();

    let delivery = webhooks::enqueue_ping(&webhook("notify").await?).await?;

    assert_eq!(delivery.payload["id"], delivery.id.to_string());

    Ok(())
}

fn failing_jobs() -> Application {
    app::testing::configure()
        .with_events(|events, _| {
            events.listen(async |_: Event<WebhookDispatching>| -> laravel::Result<()> {
                Err(laravel::Error::msg("listener exploded"))
            });
        })
        .create()
}

#[laravel::test(app = failing_jobs)]
async fn a_failed_job_marks_its_delivery_failed(_app: Application) -> laravel::Result<()> {
    let delivery = delivery(&webhook("notify").await?, "pending").await?;

    let result = SendWebhook {
        delivery_id: delivery.id,
    }
    .dispatch_sync()
    .await;

    assert!(result.is_err());
    let delivery = WebhookDelivery::find_or_fail(delivery.id).await?;
    assert_eq!(delivery.status, "failed");
    assert!(delivery.last_error.unwrap_or_default().contains("listener exploded"));

    Ok(())
}

#[laravel::test(app = failing_jobs)]
async fn a_failed_job_does_not_fail_the_transaction_that_queued_it(_app: Application) -> laravel::Result<()> {
    webhook("notify").await?;

    db::transaction(async |_| ledger::record(Entry::new("record.created")).await).await?;

    let delivery = WebhookDelivery::query().first_or_fail().await?;
    assert_eq!(delivery.status, "failed");

    Ok(())
}

fn failing_after_success() -> Application {
    app::testing::configure()
        .with_events(|events, _| {
            events.listen(async |_: Event<WebhookSucceeded>| -> laravel::Result<()> {
                Err(laravel::Error::msg("listener exploded"))
            });
        })
        .create()
}

#[laravel::test(app = failing_after_success)]
async fn a_job_failing_after_delivery_keeps_the_success(_app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let delivery = delivery(&webhook("notify").await?, "pending").await?;

    let result = SendWebhook {
        delivery_id: delivery.id,
    }
    .dispatch_sync()
    .await;

    assert!(result.is_err());
    assert_eq!(WebhookDelivery::find_or_fail(delivery.id).await?.status, "succeeded");

    Ok(())
}

fn broken_queue() -> Application {
    app::testing::configure()
        .with_envs([("QUEUE_CONNECTION", "database"), ("DB_QUEUE_TABLE", "missing_jobs")])
        .create()
}

#[laravel::test(app = broken_queue)]
async fn deliveries_that_cannot_be_queued_are_marked_failed(_app: Application) -> laravel::Result<()> {
    webhook("notify").await?;

    ledger::record(Entry::new("record.created")).await?;

    assert_eq!(WebhookDelivery::query().first_or_fail().await?.status, "failed");

    Ok(())
}

#[laravel::test]
async fn only_failed_deliveries_can_be_retried(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let webhook = webhook("notify").await?;

    for status in ["pending", "succeeded"] {
        let delivery = delivery(&webhook, status).await?;
        app.command(&format!("webhooks:retry {}", delivery.id))
            .await
            .assert_failed()
            .assert_error_output_contains("only failed deliveries can be retried");
    }
    queue.assert_nothing_pushed();

    let failed = delivery(&webhook, "failed").await?;
    let retried = webhooks::retry(failed.clone()).await?;
    assert_eq!(retried.status, "pending");
    assert!(webhooks::retry(failed).await.is_err());
    queue.assert_pushed_times::<SendWebhook>(1);

    Ok(())
}

#[laravel::test]
async fn webhooks_fan_out_only_after_commit(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    webhook("notify").await?;

    let rolled_back = db::transaction(async |_| {
        ledger::record(Entry::new("record.created")).await?;
        rollback()
    })
    .await;
    assert!(rolled_back.is_err());
    assert_eq!(WebhookDelivery::query().count().await?, 0);
    queue.assert_nothing_pushed();

    db::transaction(async |_| {
        ledger::record(Entry::new("record.created")).await?;
        assert_eq!(WebhookDelivery::query().count().await?, 0);
        Ok(())
    })
    .await?;

    assert_eq!(WebhookDelivery::query().count().await?, 1);
    queue.assert_pushed_times::<SendWebhook>(1);

    Ok(())
}

#[laravel::test]
async fn cached_tokens_are_forgotten_only_after_commit(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let role = Role::factory().create().await?;
    let issued = tokens::issue(&user, "ci", Some(3600)).await?;
    let key = format!("charter:token:{}", issued.record.id);
    tokens::authenticate(&issued.token).await?.expect("token is valid");

    let rolled_back = db::transaction(async |_| {
        user.assign_role(&role).await?;
        rollback()
    })
    .await;
    assert!(rolled_back.is_err());
    assert!(cache::has(&key).await?);

    db::transaction(async |_| {
        user.assign_role(&role).await?;
        assert!(cache::has(&key).await?);
        Ok(())
    })
    .await?;

    assert!(!cache::has(&key).await?);
    let principal = tokens::authenticate(&issued.token).await?.expect("token is valid");
    assert!(principal.roles.iter().any(|held| held.id == role.id));

    Ok(())
}

#[laravel::test]
async fn the_registry_is_invalidated_inside_and_after_a_transaction(_app: Application) -> laravel::Result<()> {
    let registry = laravel::resolve::<Registry>().await?;
    registry.snapshot().await?;

    let rolled_back = db::transaction(async |_| {
        resource("drafts").await?;
        assert!(registry.snapshot().await?.resource("drafts").is_some());
        rollback()
    })
    .await;
    assert!(rolled_back.is_err());
    assert!(registry.snapshot().await?.resource("drafts").is_none());

    let before = docs_generation().await?;
    db::transaction(async |_| {
        resource("posts").await?;
        registry::invalidate().await?;
        assert!(registry.snapshot().await?.resource("posts").is_some());
        assert_eq!(docs_generation().await?, before);
        Ok(())
    })
    .await?;

    assert!(docs_generation().await? > before);
    let committed = registry.snapshot().await?;
    assert!(committed.resource("posts").is_some());
    assert!(Arc::ptr_eq(&committed, &registry.snapshot().await?));

    Ok(())
}

#[laravel::test]
async fn pruning_removes_only_old_finished_records(app: Application) -> laravel::Result<()> {
    let webhook = webhook("notify").await?;
    let user = User::factory().create().await?;

    let succeeded = delivery(&webhook, "succeeded").await?;
    WebhookDeliveryAttempt::factory()
        .state(move |attempt, _| attempt.delivery_id(succeeded.id))
        .create()
        .await?;
    delivery(&webhook, "failed").await?;
    let pending = delivery(&webhook, "pending").await?;
    token(user.id, days_from_now(1), None).await?;
    token(user.id, days_from_now(365), Some(days_from_now(0))).await?;
    let live = token(user.id, days_from_now(365), None).await?;
    failed_job().await?;
    ledger::record(Entry::new("record.updated")).await?;

    app.travel(20.days());
    let recent = delivery(&webhook, "succeeded").await?;
    let recently_expired = token(user.id, days_from_now(0), None).await?;
    failed_job().await?;
    app.travel(15.days());

    let ledger_entries = LedgerEntry::query().count().await?;

    let pruned = pruning::prune().await?;

    assert_eq!(
        pruned,
        Pruned {
            deliveries: 2,
            tokens: 2,
            failed_jobs: 1
        }
    );
    let mut deliveries = WebhookDelivery::query().pluck(WebhookDelivery::id).await?;
    let mut expected = vec![pending.id, recent.id];
    deliveries.sort();
    expected.sort();
    assert_eq!(deliveries, expected);
    assert_eq!(WebhookDeliveryAttempt::query().count().await?, 0);

    let mut kept = AccessToken::query().pluck(AccessToken::id).await?;
    let mut expected = vec![live, recently_expired];
    kept.sort();
    expected.sort();
    assert_eq!(kept, expected);
    assert_eq!(db::table("failed_jobs").count().await?, 1);
    assert_eq!(LedgerEntry::query().count().await?, ledger_entries);

    Ok(())
}

#[laravel::test]
async fn pruning_continues_past_one_batch(app: Application) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO failed_jobs (job_id, connection, queue, payload, error, failed_at) \
         SELECT gen_random_uuid()::text, 'database', 'default', 'x', 'boom', now() FROM generate_series(1, 1005)"
    )
    .statement()
    .await?;
    app.travel(31.days());

    assert_eq!(pruning::prune().await?.failed_jobs, 1_005);
    assert_eq!(db::table("failed_jobs").count().await?, 0);

    Ok(())
}

fn pruning_disabled() -> Application {
    app::testing::configure()
        .with_env("CHARTER_PRUNE_AFTER_DAYS", "0")
        .create()
}

#[laravel::test(app = pruning_disabled)]
async fn zero_retention_disables_pruning(app: Application) -> laravel::Result<()> {
    delivery(&webhook("notify").await?, "failed").await?;
    failed_job().await?;
    app.travel(400.days());

    app.tick("prune").await?;

    assert_eq!(pruning::prune().await?, Pruned::default());
    assert_eq!(WebhookDelivery::query().count().await?, 1);
    assert_eq!(db::table("failed_jobs").count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn the_tick_and_the_schedule_prune_once_a_day(app: Application) -> laravel::Result<()> {
    failed_job_at(days_from_now(-31)).await?;

    app.tick("prune").await?;
    assert_eq!(db::table("failed_jobs").count().await?, 0);

    failed_job_at(days_from_now(-31)).await?;
    pruning::run_daily().await?;
    assert_eq!(db::table("failed_jobs").count().await?, 1);

    app.travel(1.day());
    pruning::run_daily().await?;
    assert_eq!(db::table("failed_jobs").count().await?, 0);

    Ok(())
}

async fn webhook(name: &'static str) -> laravel::Result<Webhook> {
    Webhook::factory()
        .state(move |webhook, _| webhook.name(name).events(json!(["record.created"])))
        .create()
        .await
}

async fn delivery(webhook: &Webhook, status: &'static str) -> laravel::Result<WebhookDelivery> {
    let webhook_id = webhook.id;
    WebhookDelivery::factory()
        .state(move |delivery, _| delivery.webhook_id(webhook_id).status(status))
        .create()
        .await
}

async fn resource(name: &'static str) -> laravel::Result<Resource> {
    Resource::factory()
        .state(move |resource, _| resource.name(name))
        .create()
        .await
}

async fn token(user_id: Uuid, expires_at: Timestamp, revoked_at: Option<Timestamp>) -> laravel::Result<Uuid> {
    let token = AccessToken::factory()
        .state(move |token, _| token.user_id(user_id).expires_at(expires_at).revoked_at(revoked_at))
        .create()
        .await?;
    Ok(token.id)
}

fn days_from_now(days: i64) -> Timestamp {
    laravel::now().timestamp().plus(days.days())
}

async fn failed_job() -> laravel::Result<()> {
    failed_job_at(laravel::now().timestamp()).await
}

async fn failed_job_at(failed_at: Timestamp) -> laravel::Result<()> {
    db::table("failed_jobs")
        .insert(db::values! {
            job_id: uuid7().to_string(),
            connection: "database",
            queue: "default",
            payload: "{}",
            error: "boom",
            failed_at: failed_at,
        })
        .await?;
    Ok(())
}

async fn docs_generation() -> laravel::Result<i64> {
    Ok(cache::get::<i64>("charter:docs:generation").await?.unwrap_or(0))
}

fn rollback() -> laravel::Result<()> {
    Err(laravel::Error::msg("roll back"))
}
