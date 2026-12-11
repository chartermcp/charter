use laravel::console::{Console, command};

use crate::models::Resource;

/// List resources.
#[command("resources:list")]
pub async fn list_resources(console: &mut Console) -> laravel::Result<()> {
    let resources = Resource::all_live().await?;

    console.table(
        [
            "Name",
            "Enabled",
            "Description",
            "Read Only",
            "Allow Anonymous Access",
            "ID",
        ],
        resources.into_iter().map(|resource| {
            [
                resource.name,
                if resource.enabled {
                    "Yes".to_string()
                } else {
                    "No".to_string()
                },
                resource.description.unwrap_or_else(|| "".to_string()),
                if resource.read_only {
                    "Yes".to_string()
                } else {
                    "No".to_string()
                },
                if resource.allow_anonymous_access {
                    "Yes".to_string()
                } else {
                    "No".to_string()
                },
                resource.id.to_string(),
            ]
        }),
    );

    Ok(())
}
