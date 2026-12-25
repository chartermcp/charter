use laravel::console::{Console, command};

use crate::models::Field;

use super::yes_no;
use crate::console::error;

/// List fields.
#[command("fields:list")]
pub async fn list_fields(#[arg(long)] json: bool, console: &mut Console) -> laravel::Result<u8> {
    let result = async {
        let fields = Field::all_live().await?;

        if fields.is_empty() {
            if crate::console::offer_to_create(console, "field", "fields").await? {
                error::propagate(super::create::create_field(None, None, None, None, json, console).await?)?;
            }
            return Ok(());
        }

        console.table(
            [
                "Name",
                "Field Type",
                "Content Type",
                "Display Name",
                "Description",
                "Sensitive",
                "ID",
            ],
            fields.into_iter().map(|field| {
                [
                    field.name,
                    field.field_type,
                    field.content_type.unwrap_or_default(),
                    field.display_name.unwrap_or_default(),
                    field.description.unwrap_or_default(),
                    yes_no(field.sensitive).to_string(),
                    field.id.to_string(),
                ]
            }),
        );

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
