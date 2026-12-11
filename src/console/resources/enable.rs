use laravel::{
    console::{Console, command},
    model::update,
    str::Uuid,
};

use crate::{events::ResourceEnabled, models::Resource};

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

            let options: Vec<(Uuid, String, String)> = resources
                .into_iter()
                .map(|resource| {
                    let label = format!("{} - {}", resource.name, resource.id);
                    (resource.id, resource.name, label)
                })
                .collect();

            let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

            let choice = console
                .ask("Which resource would you like to enable?")
                .required(true)
                .autocomplete({
                    let options = options.clone();
                    move |input: &str| {
                        let input = input.to_lowercase();
                        options
                            .iter()
                            .filter(|(_, name, _)| name.to_lowercase().contains(&input))
                            .map(|(_, _, label)| label.clone())
                            .collect()
                    }
                })
                .validate({
                    let labels = labels.clone();
                    move |answer: &String| {
                        if labels.iter().any(|label| label == answer) {
                            Ok(())
                        } else {
                            Err(String::from("Select a resource from the list."))
                        }
                    }
                })
                .await?;

            options
                .into_iter()
                .find(|(_, _, label)| label == &choice)
                .map(|(id, _, _)| id)
                .expect("choice was validated against options")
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
