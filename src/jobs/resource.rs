use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::str::Uuid;

use crate::models::Resource;

#[derive(Queueable)]
pub struct ProcessResource {
    pub resource: Resource,
}

#[job]
impl ProcessResource {
    async fn handle(self) -> laravel::Result<()> {
        let connection = db::default_connection()?;

        if connection.schema().has_table(&self.resource.name).await? {
            tracing::info!(
                id = %self.resource.id,
                name = %self.resource.name,
                "Resource table already exists"
            );
            return Ok(());
        }

        connection
            .schema()
            .create(&self.resource.name, |table| {
                table.uuid("id").primary();
                table.timestamps();
                table.soft_deletes();
                table.jsonb("data");
                table.index("deleted_at");
                table.index("created_at");
                table.index("data").algorithm("gin");
            })
            .await?;

        tracing::info!(
            id = %self.resource.id,
            name = %self.resource.name,
            "Resource table created"
        );

        Ok(())
    }
}

#[derive(Queueable)]
pub struct ProcessResourceDeleted {
    pub id: Uuid,
    pub name: String,
}

#[job]
impl ProcessResourceDeleted {
    async fn handle(self) -> laravel::Result<()> {
        let connection = db::default_connection()?;

        if !connection.schema().has_table(&self.name).await? {
            tracing::info!(
                id = %self.id,
                name = %self.name,
                "Resource table already removed"
            );
            return Ok(());
        }

        connection.schema().drop(&self.name).await?;

        tracing::info!(
            id = %self.id,
            name = %self.name,
            "Resource table dropped"
        );

        Ok(())
    }
}
