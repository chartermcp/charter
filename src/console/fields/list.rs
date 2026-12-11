use laravel::console::{Console, command};

use crate::models::Field;

/// List fields.
#[command("fields:list")]
pub async fn list_fields(console: &mut Console) -> laravel::Result<()> {
    let fields = Field::all_live().await?;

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
