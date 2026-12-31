use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::console::webhooks::ensure_live;
use crate::models::Webhook;
use crate::support::webhooks;

pub async fn store(webhook: Webhook) -> laravel::Result<Redirect> {
    ensure_live(&webhook)?;
    webhooks::enqueue_ping(&webhook).await?;
    inertia::flash("toast", format!("Ping queued for {}.", webhook.name))?;
    Ok(Redirect::back())
}
