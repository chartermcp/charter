use laravel::db::{self, AssertSqlSafe};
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
        let created = create_table(&self.resource.name).await?;

        tracing::info!(
            id = %self.resource.id,
            name = %self.resource.name,
            created,
            "Resource table ready"
        );

        Ok(())
    }
}

/// Create the data table behind a resource unless it exists. Returns whether it was created.
pub async fn create_table(name: &str) -> laravel::Result<bool> {
    let connection = db::default_connection()?;

    if connection.schema().has_table(name).await? {
        return Ok(false);
    }

    connection
        .schema()
        .create(name, |table| {
            table.uuid("id").primary();
            table.timestamps();
            table.soft_deletes();
            table.jsonb("data");
            table.index("deleted_at");
            table.index("created_at");
            table.index("data").algorithm("gin");
        })
        .await?;

    // Unnamed so PostgreSQL picks a free name even when the table name nears the identifier limit...
    let index = format!(
        "CREATE INDEX ON \"{}\" (updated_at DESC NULLS LAST, id) WHERE deleted_at IS NULL",
        name.replace('"', "\"\"")
    );
    connection.query(AssertSqlSafe(index)).statement().await?;

    Ok(true)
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
