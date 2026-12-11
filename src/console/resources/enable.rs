use laravel::{
    console::{Console, command},
    model::update,
    str::Uuid,
};

use crate::{events::ResourceEnabled, models::Resource};

use super::pick_resource_id;

/// Enable a resource.
#[command("resources:enable")]
pub async fn enable_resource(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let resources = Resource::query()
                .filter(Resource::deleted_at.is_null() & Resource::enabled.eq(false))
                .get()
                .await?;

            if resources.is_empty() {
                console.error("No disabled resources found.");
                return Ok(());
            }

            pick_resource_id(console, "Which resource would you like to enable?", resources).await?
        }
    };

    let mut resource = Resource::find_live_or_fail(id).await?;

    if resource.enabled {
        console.line(format!(
            "Resource {} - {} is already enabled.",
            resource.name, resource.id
        ));
        return Ok(());
    }

    if !console
        .confirm(format!("Enable resource {} - {}?", resource.name, resource.id))
        .default(false)
        .await?
    {
        console.line("Enable cancelled.");
        return Ok(());
    }

    update!(resource { enabled: true }).await?;

    ResourceEnabled { resource }.dispatch().await?;

    console.success("Resource enabled successfully.");

    Ok(())
}
