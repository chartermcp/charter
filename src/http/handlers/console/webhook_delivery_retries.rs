use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::actions::webhooks;
use crate::http::handlers::console::webhooks::ensure_live;
use crate::models::Webhook;
use crate::support::webhooks as webhook_support;

const RETRY_FAILED_ONLY: &str = "Only failed deliveries can be retried.";

pub async fn store(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    let delivery = webhooks::find_delivery(id).await?;
    let webhook = Webhook::query()
        .filter(Webhook::id.eq(delivery.webhook_id))
        .first_or_fail()
        .await?;
    ensure_live(&webhook)?;
    if !delivery.is_failed() {
        return refuse_retry();
    }

    match webhook_support::retry(delivery).await {
        Ok(_) => {
            inertia::flash("toast", "Retry queued.")?;
            Ok(Redirect::back())
        }
        Err(error) => {
            let delivery = webhooks::find_delivery(id).await?;
            if !delivery.is_failed() {
                return refuse_retry();
            }
            Err(error)
        }
    }
}

fn refuse_retry() -> laravel::Result<Redirect> {
    inertia::flash("error", RETRY_FAILED_ONLY)?;
    Ok(Redirect::back())
}
