use laravel::console::{Console, command};

use crate::models::Field;

/// List fields.
#[command("fields:list")]
pub async fn list_fields(console: &mut Console) -> laravel::Result<()> {
    let fields = Field::all_live().await?;

    if fields.is_empty() {
        if crate::console::offer_to_create(console, "field", "fields").await? {
            super::create::create_field(None, None, None, None, console).await?;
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
            "ID",
        ],
        fields.into_iter().map(|field| {
            [
                field.name,
                field.field_type,
                field.content_type.unwrap_or_default(),
                field.display_name.unwrap_or_default(),
                field.description.unwrap_or_default(),
                field.id.to_string(),
            ]
        }),
    );

    Ok(())
}
