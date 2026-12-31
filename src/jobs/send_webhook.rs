use laravel::queue::{Queueable, job};
use laravel::str::Uuid;

use crate::support::webhooks;

#[derive(Queueable)]
pub struct SendWebhook {
    pub delivery_id: Uuid,
}

#[job(timeout = 10.seconds())]
impl SendWebhook {
    async fn handle(self) -> laravel::Result<()> {
        webhooks::deliver(self.delivery_id).await
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        webhooks::abandon(self.delivery_id, &error.to_string()).await
    }
}
