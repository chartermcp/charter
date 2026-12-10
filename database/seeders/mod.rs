use laravel::db::seeder;
use laravel::model::create;

use crate::models::User;

mod resources;

pub use resources::resources;

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    create!(User::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;

    resources().await?;

    Ok(())
}
