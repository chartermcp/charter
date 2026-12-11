use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::events::FieldDeleted;
use crate::models::Field;

use super::pick_field_id;

/// Delete a field.
#[command("fields:delete")]
pub async fn delete_field(#[arg(required = false)] id: Option<Uuid>, console: &mut Console) -> laravel::Result<()> {
    let id = match id {
        Some(id) => id,
        None => {
            let fields = Field::all_live().await?;

            if fields.is_empty() {
                console.error("No fields found.");
                return Ok(());
            }

            pick_field_id(console, "Which field would you like to delete?", fields).await?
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

    FieldDeleted { field }.dispatch().await?;

    console.success("Field deleted successfully.");

    Ok(())
}
