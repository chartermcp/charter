use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::models::Field;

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

            let options: Vec<(Uuid, String, String)> = fields
                .into_iter()
                .map(|field| {
                    let label = format!("{} - {}", field.name, field.id);
                    (field.id, field.name, label)
                })
                .collect();

            let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

            let choice = console
                .ask("Which field would you like to view?")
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

    let field = Field::query()
        .filter(Field::deleted_at.is_null() & Field::id.eq(id))
        .with(Field::resources)
        .first_or_fail()
        .await?;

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
            field.name.clone(),
            field.field_type.clone(),
            field.content_type.clone().unwrap_or_default(),
            field.display_name.clone().unwrap_or_default(),
            field.description.clone().unwrap_or_default(),
            field
                .enum_values
                .as_ref()
                .map(|values| values.to_string())
                .unwrap_or_default(),
            field
                .relations
                .as_ref()
                .map(|values| values.to_string())
                .unwrap_or_default(),
            field.id.to_string(),
        ]],
    );

    let resources = field.resources;
    if !resources.is_empty() {
        console.new_line();
        console.note("Resources", "Assigned resources");
        console.table(
            ["Name", "Enabled", "ID"],
            resources.into_iter().map(|resource| {
                [
                    resource.name.clone(),
                    if resource.enabled {
                        "Yes".to_string()
                    } else {
                        "No".to_string()
                    },
                    resource.id.to_string(),
                ]
            }),
        );
    }

    Ok(())
}
