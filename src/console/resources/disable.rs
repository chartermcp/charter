use laravel::{
    console::{Console, command},
    model::update,
    str::Uuid,
};

use crate::{events::ResourceDisabled, models::Resource};

use super::pick_resource_id;

/// Disable a resource.
#[command("resources:disable")]
pub async fn disable_resource(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let resources = Resource::query()
                .filter(Resource::deleted_at.is_null() & Resource::enabled.eq(true))
                .get()
                .await?;

            if resources.is_empty() {
                console.error("No enabled resources found.");
                return Ok(());
            }

            pick_resource_id(console, "Which resource would you like to disable?", resources).await?
        }
    };

    let mut resource = Resource::find_live_or_fail(id).await?;

    if !resource.enabled {
        console.line(format!(
            "Resource {} - {} is already disabled.",
            resource.name, resource.id
        ));
        return Ok(());
    }

    if !console
        .confirm(format!("Disable resource {} - {}?", resource.name, resource.id))
        .default(false)
        .await?
    {
        console.line("Disable cancelled.");
        return Ok(());
    }

    update!(resource { enabled: false }).await?;

    ResourceDisabled { resource }.dispatch().await?;

    console.success("Resource disabled successfully.");

    Ok(())
}
