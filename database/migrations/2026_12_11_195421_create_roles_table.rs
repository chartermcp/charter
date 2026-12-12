use laravel::db::{Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_roles", |table| {
            table.uuid("id").primary();
            table.string("name").length(100);
            table.timestamps();
            table.soft_deletes();
            table.index("name");
        })
        .await?;

    let roles_name_unique = match tx.driver() {
        Driver::Postgres | Driver::Sqlite => {
            "CREATE UNIQUE INDEX _roles_name_unique ON _roles (name) WHERE deleted_at IS NULL"
        }
        Driver::MySql | Driver::MariaDb => "CREATE UNIQUE INDEX _roles_name_unique ON _roles (name)",
    };
    tx.query(roles_name_unique).statement().await?;

    Ok(())
}
