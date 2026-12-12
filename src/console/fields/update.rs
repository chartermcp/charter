use std::sync::Arc;

use laravel::{
    console::{Console, command},
    model::update,
    str::Uuid,
};

use crate::events::FieldUpdated;
use crate::models::Field;
use crate::support::names;

use super::{content_type, pick_field_id};

/// Update a field.
#[command("fields:update")]
pub async fn update_field(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let fields = Field::all_live().await?;

            if fields.is_empty() {
                console.error("No fields found.");
                return Ok(());
            }

            pick_field_id(console, "Which field would you like to update?", fields).await?
        }
    };

    let mut field = Field::find_live_or_fail(id).await?;

    let taken_names = Arc::new(
        Field::query()
            .filter(Field::deleted_at.is_null() & Field::id.ne(field.id))
            .pluck(Field::name)
            .await?,
    );

    let name = console
        .ask("Name of the field")
        .required(true)
        .default(field.name.clone())
        .validate({
            let taken_names = Arc::clone(&taken_names);
            move |name: &String| {
                names::validate_identifier(name)?;
                if taken_names.iter().any(|taken| taken == name) {
                    return Err(format!("a field named `{name}` already exists"));
                }
                Ok(())
            }
        })
        .await?;

    let content_type = content_type::ask(console, field.content_type.as_deref()).await?;

    let display_name = console
        .ask("Display name")
        .required(false)
        .default(field.display_name.clone().unwrap_or_else(|| name.clone()))
        .await?;

    let description = console
        .ask("Description of the field")
        .required(false)
        .default(field.description.clone().unwrap_or_default())
        .await?;

    let enum_values = if content_type.as_deref() == Some("enum") {
        Some(content_type::ask_enum_values(console, field.enum_values.as_ref()).await?)
    } else {
        None
    };

    let relations = if content_type.as_deref() == Some("relation") {
        Some(content_type::ask_relations(console, field.relations.as_ref()).await?)
    } else {
        None
    };

    let field_type = content_type.clone().unwrap_or_else(|| String::from("string"));
    let id = field.id.to_string();
    let enum_values_display = enum_values
        .as_ref()
        .map(|values| values.to_string())
        .unwrap_or_default();
    let relations_display = relations.as_ref().map(|values| values.to_string()).unwrap_or_default();

    console.note("Review", "Please review the updated field details.");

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
            name.as_str(),
            field_type.as_str(),
            content_type.as_deref().unwrap_or(""),
            display_name.as_str(),
            description.as_str(),
            enum_values_display.as_str(),
            relations_display.as_str(),
            id.as_str(),
        ]],
    );

    if !console.confirm("Should the field be updated?").default(true).await? {
        console.line("Update cancelled.");
        return Ok(());
    }

    update!(field {
        name,
        field_type,
        display_name: if display_name.is_empty() {
            None
        } else {
            Some(display_name)
        },
        description: if description.is_empty() {
            None
        } else {
            Some(description)
        },
        content_type,
        enum_values,
        relations,
    })
    .await?;

    FieldUpdated { field }.dispatch().await?;

    console.success("Field updated successfully.");

    Ok(())
}
