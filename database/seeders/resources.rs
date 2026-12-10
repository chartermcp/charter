use laravel::db::seeder;

use crate::models::Resource;

#[seeder]
pub async fn resources() -> laravel::Result<()> {
    Resource::factory().count(5).create().await?;
    Resource::factory().disabled().count(3).create().await?;
    Resource::factory().read_only().count(2).create().await?;

    Ok(())
}
