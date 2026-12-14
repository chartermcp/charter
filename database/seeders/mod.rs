use laravel::db::seeder;
use laravel::model::create;

use crate::models::{Role, User};

mod bindings;
mod fields;
mod permissions;
mod records;
mod resources;
mod roles;
mod samples;

pub use fields::fields;
pub use permissions::permissions;
pub use records::records;
pub use resources::resources;
pub use roles::roles;

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    let user = create!(User::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;

    roles().await?;
    fields().await?;
    resources().await?;
    permissions().await?;
    records().await?;

    let role = Role::find_live_by_name("user")
        .await?
        .ok_or_else(|| laravel::Error::msg("role `user` was not seeded"))?;
    user.assign_role(&role).await?;

    Ok(())
}
