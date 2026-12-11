use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::models::Resource;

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

            let options: Vec<(Uuid, String, String)> = resources
                .into_iter()
                .map(|resource| {
                    let label = format!("{} - {}", resource.name, resource.id);
                    (resource.id, resource.name, label)
                })
                .collect();

            let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

            let choice = console
                .ask("Which resource would you like to view?")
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

    let resource = Resource::find_live_or_fail(id).await?;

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
            resource.name,
            if resource.enabled {
                "Yes".to_string()
            } else {
                "No".to_string()
            },
            resource.description.unwrap_or_default(),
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
        ]],
    );

    Ok(())
}
