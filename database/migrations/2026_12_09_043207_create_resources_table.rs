use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_resources", |table| {
            table.uuid("id").primary();
            table.timestamps();
            table.soft_deletes();
            table.string("name").unique().index();
            table.string("description").nullable();
            table.boolean("enabled").default(false);
            table.boolean("read_only").default(false);
            table.boolean("allow_anonymous_access").default(false);

            table.unique(["name", "deleted_at"]);
        })
        .await?;

    Ok(())
}
