use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::WebhookDelivery;

/// One HTTP try for a webhook delivery.
#[model(table = "_webhook_delivery_attempts")]
pub struct WebhookDeliveryAttempt {
    pub id: Uuid,
    pub delivery_id: Uuid,
    pub attempt: i32,
    pub status_code: Option<i32>,
    pub error: Option<String>,
    pub duration_ms: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to(foreign_key = "delivery_id")]
    pub delivery: BelongsTo<WebhookDelivery>,
}

#[factory(WebhookDeliveryAttempt)]
pub struct WebhookDeliveryAttemptFactory;

impl WebhookDeliveryAttemptFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<WebhookDeliveryAttempt> {
        create!(WebhookDeliveryAttempt {
            delivery_id: Uuid::nil(),
            attempt: 1,
            status_code: Some(200),
            error: None::<String>,
            duration_ms: 12,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
    }
}
