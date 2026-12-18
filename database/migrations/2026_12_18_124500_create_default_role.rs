use laravel::db::Transaction;
use laravel::model::create;

use crate::config::charter::Charter;
use crate::models::{Role, validate_role_name};
use crate::support::names;

pub async fn migrate(_tx: &mut Transaction<'_>) -> laravel::Result<()> {
    let Some(name) = laravel::config()
        .section::<Charter>()
        .default_role_name()
        .map(names::normalize_identifier)
    else {
        return Ok(());
    };

    validate_role_name(&name).map_err(laravel::Error::msg)?;

    if Role::find_live_by_name(&name).await?.is_some() {
        return Ok(());
    }

    create!(Role {
        name: name,
        description: Some("Default role for new users".to_string()),
        created_at: laravel::now(),
        updated_at: laravel::now(),
        deleted_at: None,
    })
    .quietly()
    .await?;

    Ok(())
}
