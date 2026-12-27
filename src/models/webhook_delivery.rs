use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::models::{Webhook, WebhookDeliveryAttempt};

/// One outbound attempt series for a webhook event. The payload is frozen at enqueue time.
#[model(table = "_webhook_deliveries")]
pub struct WebhookDelivery {
    pub id: Uuid,
    pub webhook_id: Uuid,
    pub event_id: Option<Uuid>,
    pub event: String,
    pub payload: Value,
    #[default]
    pub status: String,
    #[default]
    pub attempts: i32,
    pub last_status_code: Option<i32>,
    pub last_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub webhook: BelongsTo<Webhook>,
    #[has_many(foreign_key = "delivery_id")]
    pub attempts_log: HasMany<WebhookDeliveryAttempt>,
}

impl WebhookDelivery {
    pub fn is_failed(&self) -> bool {
        self.status == "failed"
    }

    pub fn is_pending(&self) -> bool {
        self.status == "pending"
    }
}

#[factory(WebhookDelivery)]
pub struct WebhookDeliveryFactory;

impl WebhookDeliveryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<WebhookDelivery> {
        create!(WebhookDelivery {
            webhook_id: Uuid::nil(),
            event_id: None::<Uuid>,
            event: "record.created",
            payload: json!({ "id": fake.uuid(), "event": "record.created" }),
            status: "pending",
            attempts: 0,
            last_status_code: None::<i32>,
            last_error: None::<String>,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
    }
}
