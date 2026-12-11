use std::borrow::Cow;

use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::models::Field;

use super::{pick_field_id, yes_no};

/// View a field.
#[command("fields:view")]
pub async fn view_field(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let fields = Field::all_live().await?;

            if fields.is_empty() {
                console.error("No fields found.");
                return Ok(());
            }

            pick_field_id(console, "Which field would you like to view?", fields).await?
        }
    };

    let field = Field::query()
        .filter(Field::deleted_at.is_null() & Field::id.eq(id))
        .with(Field::resources)
        .first_or_fail()
        .await?;

    let id = field.id.to_string();
    let enum_values = field
        .enum_values
        .as_ref()
        .map(|values| values.to_string())
        .unwrap_or_default();
    let relations = field
        .relations
        .as_ref()
        .map(|values| values.to_string())
        .unwrap_or_default();

    console.table(
        [
            "Name",
            "Field Type",
            "Content Type",
            "Display Name",
            "Description",
            "Enum Values",
            "Relations",
            "ID",
        ],
        [[
            field.name.as_str(),
            field.field_type.as_str(),
            field.content_type.as_deref().unwrap_or(""),
            field.display_name.as_deref().unwrap_or(""),
            field.description.as_deref().unwrap_or(""),
            enum_values.as_str(),
            relations.as_str(),
            id.as_str(),
        ]],
    );

    let resources = field.resources;
    if !resources.is_empty() {
        console.new_line();
        console.note("Resources", "Assigned resources");
        console.table(
            ["Name", "Enabled", "ID"],
            resources.iter().map(|resource| {
                [
                    Cow::Borrowed(resource.name.as_str()),
                    Cow::Borrowed(yes_no(resource.enabled)),
                    Cow::Owned(resource.id.to_string()),
                ]
            }),
        );
    }

    Ok(())
}
