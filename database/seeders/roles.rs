use laravel::db::seeder;
use laravel::model::create;

use crate::models::Role;

const ROLES: [(&str, &str); 4] = [
    ("admin", "Full access to every resource"),
    ("editor", "Creates and edits records"),
    ("user", "Reads records"),
    ("viewer", "Read-only access"),
];

#[seeder]
pub async fn roles() -> laravel::Result<()> {
    for (name, description) in ROLES {
        if Role::find_live_by_name(name).await?.is_some() {
            continue;
        }

        create!(Role {
            name: name.to_string(),
            description: Some(description.to_string()),
            created_at: laravel::now(),
            updated_at: laravel::now(),
            deleted_at: None,
        })
        .await?;
    }

    Ok(())
}
