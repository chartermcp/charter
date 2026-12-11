use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::events::FieldDeleted;
use crate::models::Field;

/// Delete a field.
#[command("fields:delete")]
pub async fn delete_field(
    #[arg(required = false)] id: Option<Uuid>,
    console: &mut Console,
) -> laravel::Result<()> {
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
                .ask("Which field would you like to delete?")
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

    if !console
        .confirm(format!("Delete field {} - {}?", field.name, field.id))
        .default(false)
        .await?
    {
        console.line("Deletion cancelled.");
        return Ok(());
    }

    field.resources().sync(&Vec::<Uuid>::new()).await?;
    field.soft_delete().await?;

    FieldDeleted {
        field: field.clone(),
    }
    .dispatch()
    .await?;

    console.success("Field deleted successfully.");

    Ok(())
}
