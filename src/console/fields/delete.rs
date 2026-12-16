use laravel::{
    console::{Console, command},
    str::Uuid,
};

use crate::actions::fields;
use crate::models::Field;

use super::pick_field_id;

use crate::console::error;

/// Delete a field.
#[command("fields:delete")]
pub async fn delete_field(
    #[arg(required = false)] id: Option<Uuid>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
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

        let field = Field::find_live_or_fail(id).await?;

        if !console
            .confirm(format!("Delete field {} - {}?", field.name, field.id))
            .default(false)
            .await?
        {
            console.line("Deletion cancelled.");
            return Ok(());
        }

        fields::delete(field.id).await?;

        console.success("Field deleted successfully.");

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}
