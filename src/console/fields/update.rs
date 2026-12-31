use std::sync::Arc;

use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::fields::{self, FieldChanges};
use crate::console::error;
use crate::models::Field;
use crate::support::names;

use super::{content_type, pick_field_id};

/// Update a field.
#[command("fields:update")]
pub async fn update_field(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let id = match id {
            Some(id) => id,
            None => {
                if !Field::query().filter(Field::deleted_at.is_null()).exists().await? {
                    console.error("No fields found.");
                    return Ok(());
                }

                pick_field_id(console, "Which field would you like to update?").await?
            }
        };

        let field = Field::find_live_or_fail(id).await?;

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

        let sensitive = super::ask_sensitive(console, content_type.as_deref(), field.sensitive).await?;

        let field_type = content_type.clone().unwrap_or_else(|| String::from("string"));
        let id = field.id.to_string();
        let enum_values_display = enum_values.as_ref().map_or_default(std::string::ToString::to_string);
        let relations_display = relations.as_ref().map_or_default(std::string::ToString::to_string);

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
                "Sensitive",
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
                super::yes_no(sensitive),
                id.as_str(),
            ]],
        );

        if !console.confirm("Should the field be updated?").default(true).await? {
            console.line("Update cancelled.");
            return Ok(());
        }

        fields::patch(
            field.id,
            FieldChanges {
                name: Some(name),
                content_type: Some(content_type.unwrap_or_default()),
                display_name: Some(display_name),
                description: Some(description),
                enum_values,
                relations,
                sensitive: Some(sensitive),
            },
        )
        .await?;

        console.success("Field updated successfully.");

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
