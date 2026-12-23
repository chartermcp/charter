use laravel::model::{model, update};
use laravel::time::Timestamp;

/// The singleton operator switch for Assistant.
#[model]
pub struct AiSetting {
    pub id: i32,
    #[default]
    pub enabled: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl AiSetting {
    pub const SINGLETON_ID: i32 = 1;

    pub async fn current() -> laravel::Result<Self> {
        Self::query()
            .filter(Self::id.eq(Self::SINGLETON_ID))
            .first_or_fail()
            .await
    }

    pub async fn is_enabled() -> laravel::Result<bool> {
        Ok(Self::current().await?.enabled)
    }

    pub async fn set_enabled(enabled: bool) -> laravel::Result<Self> {
        let mut setting = Self::current().await?;

        if setting.enabled != enabled {
            update!(setting {
                enabled: enabled,
                updated_at: laravel::now(),
            })
            .await?;
        }

        Ok(setting)
    }
}
