use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::resources;
use crate::models::Resource;

use super::pick_resource_id;

use crate::console::error;

/// Delete a resource.
#[command("resources:delete")]
pub async fn delete_resource(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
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

        let resource = Resource::find_live_or_fail(id).await?;

        if !console
            .confirm(format!("Delete resource {} - {}?", resource.name, resource.id))
            .default(false)
            .await?
        {
            console.line("Deletion cancelled.");
            return Ok(());
        }

        resources::delete(resource.id).await?;

        console.success("Resource deleted successfully.");

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
