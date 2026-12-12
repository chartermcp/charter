use laravel::{
    console::{Console, command},
    model::joined,
    str::Uuid,
};

use crate::models::{Field, Resource, ResourceField};
use crate::support::ledger::{self, Link};

use super::{binding, pick_field_id};
use crate::console::resources::pick_resource_id;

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

            let id = pick_field_id(console, "Which field should be attached?", fields).await?;
            Field::find_live_or_fail(id).await?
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

            let id = pick_resource_id(console, "Which resource should this field be attached to?", resources).await?;
            Resource::find_live_or_fail(id).await?
        }
    };

    if field.resources().joined().find(resource.id).await?.is_some() {
        return Err(laravel::Error::msg(format!(
            "field `{}` is already attached to resource `{}`",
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

    ledger::record_link(Link::Attached, &field, &resource).await?;

    console.success(format!(
        "Field `{}` attached to resource `{}` ({} validation rule{}).",
        field.name,
        resource.name,
        rule_count,
        if rule_count == 1 { "" } else { "s" }
    ));

    Ok(())
}
