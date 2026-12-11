use laravel::{
    console::{Console, command},
    model::update,
    str::Uuid,
};

use crate::events::FieldUpdated;
use crate::models::Field;
use crate::support::names;

use super::content_type;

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

            let options: Vec<(Uuid, String, String)> = fields
                .into_iter()
                .map(|field| {
                    let label = format!("{} - {}", field.name, field.id);
                    (field.id, field.name, label)
                })
                .collect();

            let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

            let choice = console
                .ask("Which field would you like to update?")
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

            options
                .into_iter()
                .find(|(_, _, label)| label == &choice)
                .map(|(id, _, _)| id)
                .expect("choice was validated against options")
        }
    };

    let mut field = Field::find_live_or_fail(id).await?;

    let taken_names = Field::query()
        .filter(Field::deleted_at.is_null() & Field::id.ne(field.id))
        .pluck(Field::name)
        .await?;

    let name = console
        .ask("Name of the field")
        .required(true)
        .default(field.name.clone())
        .validate({
            let taken_names = taken_names.clone();
            move |name: &String| {
                names::validate_identifier(name)?;
                if taken_names.iter().any(|taken| taken == name) {
                    return Err(format!("A field named `{name}` already exists"));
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
            name.clone(),
            field_type.clone(),
            content_type.clone().unwrap_or_default(),
            display_name.clone(),
            description.clone(),
            enum_values
                .as_ref()
                .map(|values| values.to_string())
                .unwrap_or_default(),
            relations.as_ref().map(|values| values.to_string()).unwrap_or_default(),
            field.id.to_string(),
        ]],
    );

    if !console.confirm("Should the field be updated?").default(true).await? {
        console.line("Update cancelled.");
        return Ok(());
    }

    update!(field {
        name: name,
        field_type: field_type,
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
        content_type: content_type,
        enum_values: enum_values,
        relations: relations,
    })
    .await?;

    FieldUpdated { field }.dispatch().await?;

    console.success("Field updated successfully.");

    Ok(())
}
