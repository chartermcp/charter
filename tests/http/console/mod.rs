mod access;
mod batched_lists;
mod dashboard;
mod fields;
mod permissions;
mod profile;
mod record_permissions;
mod records;
mod resources;
mod sensitive;
mod system;
mod tokens;
mod users_tokens;
mod webhooks;

use app::models::{Role, User};

pub async fn create_admin() -> laravel::Result<(User, Role)> {
    let role = match Role::find_live_by_name("admin").await? {
        Some(role) => role,
        None => Role::factory().state(|role, _| role.name("admin")).create().await?,
    };
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    Ok((user, role))
}
