use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::actions::webhooks;
use crate::support::webhooks as webhook_support;

pub async fn store(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    let delivery = webhooks::find_delivery(id).await?;
    webhook_support::retry(delivery).await?;
    inertia::flash("toast", "Retry queued.")?;
    Ok(Redirect::back())
}
