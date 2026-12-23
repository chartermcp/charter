use laravel::crypt::Encrypted;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;
use crate::support::ledger::Ledgered;

/// A named provider API key. A null `user_id` marks a system key shared with every signed-in user.
#[model]
pub struct AiProviderKey {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub name: String,
    pub provider: String,
    #[serde(skip)]
    pub encrypted_key: Option<Encrypted<String>>,
    pub key_prefix: Option<String>,
    #[default]
    pub enabled: bool,
    #[default]
    pub is_default: bool,
    pub created_by: Option<Uuid>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
}

impl AiProviderKey {
    pub fn is_system(&self) -> bool {
        self.user_id.is_none()
    }

    pub fn secret(&self) -> Option<&str> {
        self.encrypted_key.as_ref().map(AsRef::as_ref)
    }

    /// Keys visible to `user`: their own keys and every system key.
    pub async fn visible_to(user: &User) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::user_id.eq(user.id) | Self::user_id.is_null())
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await
    }

    pub async fn owned_by(user: &User) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::user_id.eq(user.id))
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await
    }

    pub async fn system_keys() -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::user_id.is_null())
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await
    }
}

impl Ledgered for AiProviderKey {
    const TYPE: &'static str = "ai_provider_key";
    const HIDDEN: &'static [&'static str] = &["encrypted_key"];

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.name.clone()
    }

    fn ledger_related(&self) -> Vec<(&'static str, String)> {
        self.user_id
            .map(|user_id| vec![("user_id", user_id.to_string())])
            .unwrap_or_default()
    }
}

#[factory(AiProviderKey)]
pub struct AiProviderKeyFactory;

impl AiProviderKeyFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<AiProviderKey> {
        create!(AiProviderKey {
            user_id: None::<Uuid>,
            name: fake.word(),
            provider: "openai",
            encrypted_key: Some("sk-test-secret"),
            key_prefix: Some("sk-t"),
            enabled: true,
            is_default: false,
            created_by: None::<Uuid>,
        })
    }
}
