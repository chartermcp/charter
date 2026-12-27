use laravel::inertia;
use laravel::prelude::*;

use crate::models::Webhook;
use crate::support::webhooks;

pub async fn store(webhook: Webhook) -> laravel::Result<Redirect> {
    webhooks::enqueue_ping(&webhook).await?;
    inertia::flash("toast", format!("Ping queued for {}.", webhook.name))?;
    Ok(Redirect::back())
}
