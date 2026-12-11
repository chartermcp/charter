use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::models::Resource;

use super::{pick_resource_id, yes_no};

/// View a resource.
#[command("resources:view")]
pub async fn view_resource(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let resources = Resource::all_live().await?;

            if resources.is_empty() {
                console.error("No resources found.");
                return Ok(());
            }

            pick_resource_id(console, "Which resource would you like to view?", resources).await?
        }
    };

    let resource = Resource::find_live_or_fail(id).await?;
    let id = resource.id.to_string();

    console.table(
        [
            "Name",
            "Enabled",
            "Description",
            "Read Only",
            "Allow Anonymous Access",
            "ID",
        ],
        [[
            resource.name.as_str(),
            yes_no(resource.enabled),
            resource.description.as_deref().unwrap_or(""),
            yes_no(resource.read_only),
            yes_no(resource.allow_anonymous_access),
            id.as_str(),
        ]],
    );

    Ok(())
}
