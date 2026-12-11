use laravel::{
    console::{Console, command},
    model::joined,
    str::Uuid,
};

use crate::models::{Field, Resource, ResourceField};

use super::binding;

/// Attach a field to a resource with binding rules.
#[command("fields:attach")]
pub async fn attach_field(
    #[arg(required = false)] field_id: Option<Uuid>,
    #[arg(required = false)] resource_id: Option<Uuid>,
    console: &mut Console,
) -> laravel::Result<()> {
    let field = match field_id {
        Some(id) => Field::find_live_or_fail(id).await?,
        None => {
            let fields = Field::all_live().await?;

            if fields.is_empty() {
                console.error("No fields found.");
                return Ok(());
            }

            pick_field(console, fields).await?
        }
    };

    let resource = match resource_id {
        Some(id) => Resource::find_live_or_fail(id).await?,
        None => {
            let resources = Resource::all_live().await?;

            if resources.is_empty() {
                console.error("No resources found.");
                return Ok(());
            }

            pick_resource(console, resources).await?
        }
    };

    if field.resources().joined().find(resource.id).await?.is_some() {
        return Err(laravel::Error::msg(format!(
            "Field `{}` is already attached to resource `{}`",
            field.name, resource.name
        )));
    }

    let binding = binding::ask(console, &field, &resource).await?;
    let rule_count = binding.rule_count();

    if !console
        .confirm(format!(
            "Attach field `{}` to resource `{}`?",
            field.name, resource.name
        ))
        .default(true)
        .await?
    {
        console.line("Attachment cancelled.");
        return Ok(());
    }

    field
        .resources()
        .attach((
            &resource,
            joined!(ResourceField {
                required: binding.required,
                sortable: binding.sortable,
                searchable: binding.searchable,
                unique: binding.unique,
                default_value: binding.default_value,
                validations: binding.validations,
                generated_from: binding.generated_from,
            }),
        ))
        .await?;

    console.success(format!(
        "Field `{}` attached to resource `{}` ({} validation rule{}).",
        field.name,
        resource.name,
        rule_count,
        if rule_count == 1 { "" } else { "s" }
    ));

    Ok(())
}

async fn pick_field(console: &mut Console, fields: Vec<Field>) -> laravel::Result<Field> {
    let options: Vec<(Uuid, String, String)> = fields
        .into_iter()
        .map(|field| {
            let label = format!("{} - {}", field.name, field.id);
            (field.id, field.name, label)
        })
        .collect();

    let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

    let choice = console
        .ask("Which field should be attached?")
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
                    Err(String::from("Select a field from the list."))
                }
            }
        })
        .await?;

    let id = options
        .into_iter()
        .find(|(_, _, label)| label == &choice)
        .map(|(id, _, _)| id)
        .expect("choice was validated against options");

    Field::find_live_or_fail(id).await
}

async fn pick_resource(console: &mut Console, resources: Vec<Resource>) -> laravel::Result<Resource> {
    let options: Vec<(Uuid, String, String)> = resources
        .into_iter()
        .map(|resource| {
            let label = format!("{} - {}", resource.name, resource.id);
            (resource.id, resource.name, label)
        })
        .collect();

    let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

    let choice = console
        .ask("Which resource should this field be attached to?")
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

    let id = options
        .into_iter()
        .find(|(_, _, label)| label == &choice)
        .map(|(id, _, _)| id)
        .expect("choice was validated against options");

    Resource::find_live_or_fail(id).await
}
