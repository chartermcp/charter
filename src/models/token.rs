use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;
use crate::support::ledger::Ledgered;

/// The record behind an issued access token. The token string itself is never stored: its `id`
/// is the `jti` claim, and revoking the row is what ends the token's life.
#[model(table = "_tokens")]
pub struct AccessToken {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub expires_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl AccessToken {
    pub fn is_live(&self) -> bool {
        self.revoked_at.is_none() && !self.expires_at.is_past()
    }
}

impl Ledgered for AccessToken {
    const TYPE: &'static str = "token";

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.name.clone()
    }

    fn ledger_related(&self) -> Vec<(&'static str, String)> {
        vec![("user_id", self.user_id.to_string())]
    }
}

#[factory(AccessToken)]
pub struct AccessTokenFactory;

impl AccessTokenFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<AccessToken> {
        create!(AccessToken {
            user_id: Uuid::nil(),
            name: fake.word(),
            expires_at: laravel::now().timestamp().plus(1.hour()),
            revoked_at: None,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
    }
}
