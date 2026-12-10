use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;

use crate::models::Resource;

#[derive(Queueable)]
pub struct ProcessResource {
    pub resource_id: Uuid,
}

#[job]
impl ProcessResource {
    async fn handle(self) -> laravel::Result<()> {
        let resource = Resource::find_or_fail(self.resource_id).await?;

        let connection = db::default_connection()?;
        
        // check if the resource table already exists, if it does, we don't need to process it again
        if connection.schema().has_table(resource.name.clone()).await? {
            tracing::debug!(id = ?self.resource_id, "Resource already processed and table exists");
            return Ok(());
        }

        // create the resource table
        connection
            .schema()
            .create(resource.name.clone(), |table| {
                table.uuid("id").primary();
                table.timestamps();
                table.soft_deletes();
                table.jsonb("data");
            })
            .await?;

        tracing::debug!(id = ?self.resource_id, "Resource processed and table created");

        Ok(())
    }
}

#[derive(Queueable)]
pub struct ProcessResourceDeleted {
    pub resource_id: Uuid,
}

#[job]
impl ProcessResourceDeleted {
    async fn handle(self) -> laravel::Result<()> {
        let resource = Resource::find_or_fail(self.resource_id).await?;

        let connection = db::default_connection()?;

        // check if the table has not already been deleted
        if !connection.schema().has_table(resource.name.clone()).await? {
            tracing::debug!(id = ?self.resource_id, "resource table has already been removed");
            return Ok(());
        }

        // create the resource table
        connection
            .schema()
            .create(resource.name.clone(), |table| {
                table.uuid("id").primary();
                table.timestamps();
                table.soft_deletes();
                table.jsonb("data");
            })
            .await?;

        tracing::debug!(id = ?self.resource_id, "Resource processed and table created");

        Ok(())
    }
}
