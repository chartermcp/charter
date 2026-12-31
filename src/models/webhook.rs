use laravel::model::{Faker, HasMany, HasOne, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::models::WebhookDelivery;
use crate::support::ledger::Ledgered;

/// One custom request header. The value is always an environment variable name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookHeader {
    pub name: String,
    pub value_env: String,
}

/// An outbound webhook subscribed to ledger actions.
#[model(table = "_webhooks")]
pub struct Webhook {
    pub id: Uuid,
    pub name: String,
    pub url: String,
    #[default]
    pub enabled: bool,
    #[default]
    pub events: Value,
    pub secret_env: Option<String>,
    #[default]
    pub headers: Value,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,

    #[has_many]
    pub deliveries: HasMany<WebhookDelivery>,
    #[has_one(latest_of_many = WebhookDelivery::created_at)]
    pub latest_delivery: HasOne<Option<WebhookDelivery>>,
}

impl Webhook {
    pub async fn all_live() -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::deleted_at.is_null())
            .order_by(Self::name)
            .get()
            .await
    }

    pub async fn find_live_or_fail(id: Uuid) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::deleted_at.is_null() & Self::id.eq(id))
            .first_or_fail()
            .await
    }

    pub async fn find_live_by_name_or_fail(name: &str) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::deleted_at.is_null() & Self::name.eq(name))
            .first_or_fail()
            .await
    }

    pub async fn soft_delete(&mut self) -> laravel::Result<()> {
        laravel::model::update!(self {
            deleted_at: Some(laravel::now())
        })
        .await?;
        Ok(())
    }

    pub fn event_list(&self) -> Vec<String> {
        strings(&self.events)
    }

    pub fn header_list(&self) -> Vec<WebhookHeader> {
        serde_json::from_value(self.headers.clone()).unwrap_or_default()
    }

    pub fn signing_env(&self) -> &str {
        self.secret_env
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(crate::support::webhooks::DEFAULT_SECRET_ENV)
    }
}

impl Ledgered for Webhook {
    const TYPE: &'static str = "webhook";
    const HIDDEN: &'static [&'static str] = &[];

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.name.clone()
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned)
        .collect()
}

#[factory(Webhook)]
pub struct WebhookFactory;

impl WebhookFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Webhook> {
        create!(Webhook {
            name: fake.word(),
            url: "https://hooks.example.com/charter",
            enabled: true,
            events: json!(["record.*"]),
            secret_env: None::<String>,
            headers: json!([]),
            created_at: laravel::now(),
            updated_at: laravel::now(),
            deleted_at: None::<Timestamp>,
        })
    }
}
