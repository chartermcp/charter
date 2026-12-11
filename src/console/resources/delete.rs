use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::{events::ResourceDeleted, models::Resource};

use super::pick_resource_id;

/// Delete a resource.
#[command("resources:delete")]
pub async fn delete_resource(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let resources = Resource::all_live().await?;

            if resources.is_empty() {
                console.error("No resources found.");
                return Ok(());
            }

            pick_resource_id(console, "Which resource would you like to delete?", resources).await?
        }
    };

    let mut resource = Resource::find_live_or_fail(id).await?;

    if !console
        .confirm(format!("Delete resource {} - {}?", resource.name, resource.id))
        .default(false)
        .await?
    {
        console.line("Deletion cancelled.");
        return Ok(());
    }

    resource.soft_delete().await?;

    ResourceDeleted { resource }.dispatch().await?;

    console.success("Resource deleted successfully.");

    Ok(())
}
