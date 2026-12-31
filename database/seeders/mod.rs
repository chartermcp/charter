use laravel::db::seeder;
use laravel::model::create;

use crate::models::{Role, User};

mod assistant_metrics;
mod bindings;
mod fields;
mod ledger;
mod permissions;
mod records;
mod resources;
mod roles;
mod samples;
mod tokens;
mod users;

pub use assistant_metrics::assistant_metrics;
pub use fields::fields;
pub use ledger::ledger;
pub use permissions::permissions;
pub use records::records;
pub use resources::resources;
pub use roles::roles;
pub use tokens::tokens;
pub use users::users;

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    crate::support::ledger::mute();

    let user = create!(User::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;

    roles().await?;
    fields().await?;
    resources().await?;
    permissions().await?;
    users().await?;
    records().await?;
    tokens().await?;
    ledger().await?;
    assistant_metrics().await?;

    let role = Role::find_live_by_name("user")
        .await?
        .ok_or_else(|| laravel::Error::msg("role `user` was not seeded"))?;
    user.assign_role(&role).await?;

    Ok(())
}
