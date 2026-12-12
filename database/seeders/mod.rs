use laravel::db::seeder;
use laravel::model::create;

use crate::models::User;

mod fields;
mod permissions;
mod resources;
mod roles;

pub use fields::fields;
pub use permissions::permissions;
pub use resources::resources;
pub use roles::roles;

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    create!(User::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;

    roles().await?;
    fields().await?;
    resources().await?;
    permissions().await?;

    Ok(())
}
